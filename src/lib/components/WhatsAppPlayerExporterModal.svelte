<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { projectStore, isTauriDesktop } from '$lib/stores/projectStore.svelte';
  import { renderDrawingsToDataUrl } from '$lib/export/telestrationRenderer';
  import { resolveClipHomographyAtTime } from '$lib/pitch/homographyCalibration';
  import { hasAnimatedTelestration } from '$lib/tracking/playerTracker';
  import {
    getEffectiveFreezeStopsForTag,
    toSpeedSegmentsExportPayload,
    estimateClipRenderedDuration,
    burnAnimatedTelestrationPipe,
    prepareClipAiSilhouetteMasks,
    type FreezeStopExportPayload,
  } from '$lib/export/freezeStops';
  import { buildWatermarkExportPayload } from '$lib/export/watermark';
  import {
    Share2,
    MessageCircle,
    X,
    Users,
    CheckCircle2,
    Film,
    Download,
    Clock,
    HardDrive,
    ExternalLink,
  } from 'lucide-svelte';

  interface Props {
    isOpen: boolean;
    onClose: () => void;
  }

  let { isOpen, onClose }: Props = $props();

  const ROSTER = $derived(
    projectStore.roster.map((p) => projectStore.getPlayerDisplayLabel(p))
  );

  let selectedPlayer = $state('');
  let includeTelestrationAndVoice = $state(true);
  let isExporting = $state(false);
  let progress = $state(0);
  let statusMessage = $state('');
  let successFilePath = $state<string | null>(null);

  $effect(() => {
    if (ROSTER.length > 0 && !ROSTER.includes(selectedPlayer)) {
      selectedPlayer = ROSTER[0];
    } else if (ROSTER.length === 0 && selectedPlayer) {
      selectedPlayer = '';
    }
  });

  // Clips involving selected player (including multi-player tags)
  let playerClips = $derived(
    selectedPlayer
      ? projectStore.tags.filter((t) => {
          const raw = t.playersInvolved?.length
            ? t.playersInvolved
            : t.playerLabel
              ? [t.playerLabel]
              : [];
          return raw.some((p) => projectStore.normalizePlayerLabel(p) === selectedPlayer);
        })
      : []
  );

  const selectedPlayerWhatsapp = $derived.by(() => {
    const activeMatch = projectStore.roster.find(
      (p) => projectStore.getPlayerDisplayLabel(p) === selectedPlayer
    );
    if (activeMatch?.whatsapp?.trim()) return activeMatch.whatsapp.trim();
    for (const club of projectStore.clubLibrary) {
      const cp = club.players.find(
        (p) => `${p.num.startsWith('#') ? p.num : `#${p.num}`} ${p.name}`.trim() === selectedPlayer
      );
      if (cp?.whatsapp?.trim()) return cp.whatsapp.trim();
    }
    return '';
  });

  function buildWhatsAppChatUrl(rawNumber: string): string | null {
    let digits = rawNumber.replace(/\D/g, '');
    if (digits.startsWith('0')) digits = `62${digits.slice(1)}`;
    if (digits.length < 8) return null;
    const text = `Halo ${selectedPlayer}, ini video evaluasi ${playerClips.length} momen dari laga ${projectStore.videoTitle}.`;
    return `https://wa.me/${digits}?text=${encodeURIComponent(text)}`;
  }

  async function handleOpenWhatsAppChat() {
    const url = buildWhatsAppChatUrl(selectedPlayerWhatsapp);
    if (!url) return;
    if (isTauriDesktop()) {
      const { openUrl } = await import('@tauri-apps/plugin-opener');
      await openUrl(url);
    } else {
      window.open(url, '_blank', 'noopener,noreferrer');
    }
  }

  let totalDurationSec = $derived(
    playerClips.reduce((acc, c) => {
      return acc + estimateClipRenderedDuration(c, includeTelestrationAndVoice);
    }, 0)
  );

  // Approximate file size at 720p ~1.8Mbps
  let estimatedMb = $derived((totalDurationSec * 0.22).toFixed(1));

  async function exportWhatsAppPackage() {
    if (playerClips.length === 0) {
      statusMessage = `Tidak ada momen klip yang tercatat untuk ${selectedPlayer}.`;
      return;
    }

    if (!isTauriDesktop()) {
      statusMessage = 'Ekspor MP4 WhatsApp membutuhkan aplikasi desktop Tauri.';
      return;
    }

    if (
      !projectStore.videoFilePath ||
      (!projectStore.videoFilePath.startsWith('/') && !/^[A-Za-z]:[\\/]/.test(projectStore.videoFilePath))
    ) {
      statusMessage = 'Path video absolut tidak ditemukan. Buka video lewat tombol "Pilih Video" di Hub Proyek.';
      return;
    }

    try {
      const { save } = await import('@tauri-apps/plugin-dialog');
      const cleanPlayer = selectedPlayer.replace(/[^a-zA-Z0-9]/g, '_');
      const outPath = await save({
        title: `Simpan Paket Video WhatsApp (${selectedPlayer})`,
        defaultPath: `WhatsApp_Evaluasi_${cleanPlayer}.mp4`,
        filters: [{ name: 'MP4 Video', extensions: ['mp4'] }],
      });
      if (!outPath) return;

      isExporting = true;
      await invoke('reset_ffmpeg_cancel_flag').catch(() => {});
      progress = 10;
      statusMessage = `Memotong ${playerClips.length} klip khusus untuk ${selectedPlayer}...`;
      successFilePath = null;

      const tempDir = await invoke<string>('get_temp_dir');
      const sep = tempDir.endsWith('/') || tempDir.endsWith('\\') ? '' : '/';
      const watermarkPayload = await buildWatermarkExportPayload(
        projectStore.clubLogoDataUrl,
        projectStore.watermarkConfig
      );
      const renderedClips: string[] = [];

      for (let i = 0; i < playerClips.length; i++) {
        const clip = playerClips[i];
        const tempPath = `${tempDir}${sep}futsaltag_wa_clip_${i}_${Date.now()}.mp4`;

        const drawings = includeTelestrationAndVoice ? clip.drawings || [] : [];
        const hasDrawings = drawings.length > 0;
        const hasSubtitle =
          includeTelestrationAndVoice &&
          Boolean(
            clip.burnSubtitle &&
              (clip.voiceoverTranscript?.trim() || (clip.subtitleCues?.length ?? 0) > 0)
          );
        const effectiveStops = includeTelestrationAndVoice
          ? getEffectiveFreezeStopsForTag(clip)
          : [];
        const appendCleanReplay =
          includeTelestrationAndVoice && Boolean(clip.appendCleanReplay);
        const freezeSec =
          effectiveStops[0]?.time ??
          clip.freezeTimestamp ??
          (clip.startTime + clip.endTime) / 2;

        const clipDur = Math.max(0.2, clip.endTime - clip.startTime);
        const waOverlayFps = clipDur <= 15 ? 20 : 15;
        const isAnimated =
          hasDrawings &&
          (hasAnimatedTelestration(
            drawings,
            clip.startTime,
            clip.endTime,
            clip.courtCalibrationFrames
          ) ||
            effectiveStops.length === 0);
        const waSilCtx = hasDrawings
          ? await prepareClipAiSilhouetteMasks({
              inputPath: projectStore.videoFilePath,
              startTime: clip.startTime,
              endTime: clip.endTime,
              drawings,
              chromaConfig: projectStore.chromaFloorConfig,
              isAnimated,
              overlayFps: waOverlayFps,
              freezeStops: effectiveStops,
              hasCourtPanning: (clip.courtCalibrationFrames?.length ?? 0) > 1,
              onStatus: (m) => {
                statusMessage = `Klip ${i + 1}/${playerClips.length}: ${m}`;
              },
            })
          : { getMaskAtTime: () => null, maskCount: 0 };

        const freezeStopsPayload: FreezeStopExportPayload[] = effectiveStops.map((st) => ({
          time: st.time,
          duration: st.duration,
          overlay_base64:
            hasDrawings || hasSubtitle
              ? renderDrawingsToDataUrl(drawings, 1280, 720, st.time, {
                  homographyResult: resolveClipHomographyAtTime(clip, st.time),
                  courtCalibrationFrames: clip.courtCalibrationFrames ?? null,
                  courtCalibrationAnchorTime: clip.courtCalibrationAnchorTime ?? null,
                  chromaConfig: projectStore.chromaFloorConfig,
                  silhouetteMask: waSilCtx.getMaskAtTime(st.time),
                  clipStartTime: clip.startTime,
                  clipEndTime: clip.endTime,
                  subtitleText: clip.voiceoverTranscript,
                  subtitleCues: clip.subtitleCues,
                  burnSubtitle: clip.burnSubtitle,
                  animElapsedSec: 1.0,
                }) || null
              : null,
        }));

        const voiceoverBase64 = includeTelestrationAndVoice ? (clip.voiceoverAudioBase64 || null) : null;
        const speedSegmentsPayload = toSpeedSegmentsExportPayload(clip);

        if (isAnimated) {
          const zoomTarget = drawings.find((d) => d.cameraZoomTarget)?.cameraZoomTarget;
          await burnAnimatedTelestrationPipe({
            inputPath: projectStore.videoFilePath,
            outputPath: tempPath,
            startSec: clip.startTime,
            durationSec: clipDur,
            overlayWidth: 1280,
            overlayHeight: 720,
            overlayFps: waOverlayFps,
            targetHeight: 720,
            freezeSec,
            pauseDuration: effectiveStops[0]?.duration ?? clip.pauseDuration ?? 3.0,
            freezeOverlayBase64: freezeStopsPayload[0]?.overlay_base64 ?? null,
            cameraZoom: zoomTarget ? [zoomTarget.x, zoomTarget.y, zoomTarget.scale] : null,
            voiceoverBase64,
            freezeStops: freezeStopsPayload.length > 0 ? freezeStopsPayload : null,
            appendCleanReplay,
            speedSegments: speedSegmentsPayload.length > 0 ? speedSegmentsPayload : null,
            watermark: watermarkPayload,
            tag: {
              startTime: clip.startTime,
              endTime: clip.endTime,
              drawings,
              voiceoverTranscript: clip.voiceoverTranscript,
              subtitleCues: clip.subtitleCues,
              burnSubtitle: clip.burnSubtitle,
              courtCalibrationPoints: clip.courtCalibrationPoints,
              courtCalibrationFrames: clip.courtCalibrationFrames,
              courtCalibrationAnchorTime: clip.courtCalibrationAnchorTime,
            },
            chromaConfig: projectStore.chromaFloorConfig,
            getSilhouetteMaskAtTime: waSilCtx.getMaskAtTime,
          });
        } else {
          await invoke<string>('export_whatsapp_clip_ffmpeg', {
            inputPath: projectStore.videoFilePath,
            outputPath: tempPath,
            startSec: clip.startTime,
            durationSec: clip.endTime - clip.startTime,
            freezeSec,
            pauseDuration: effectiveStops[0]?.duration ?? clip.pauseDuration ?? 3.0,
            overlayBase64: freezeStopsPayload[0]?.overlay_base64 ?? null,
            voiceoverBase64,
            freezeStops: freezeStopsPayload.length > 0 ? freezeStopsPayload : null,
            appendCleanReplay,
            speedSegments: speedSegmentsPayload.length > 0 ? speedSegmentsPayload : null,
            watermark: watermarkPayload,
          });
        }

        renderedClips.push(tempPath);
        progress = 10 + Math.floor(((i + 1) / playerClips.length) * 70);
      }

      statusMessage = 'Menggabungkan kompilasi video ringkas WhatsApp...';
      await invoke<string>('concat_playlist_ffmpeg', {
        clipPaths: renderedClips,
        outputPath: outPath,
        cleanupInputs: true,
      });

      progress = 100;
      statusMessage = `Berhasil! Paket video WhatsApp tersimpan: ${outPath}`;
      successFilePath = outPath;
      projectStore.notifyMp4ExportCompleted();
    } catch (err: any) {
      statusMessage = `Gagal ekspor: ${err?.message || err}`;
    } finally {
      isExporting = false;
    }
  }
</script>

{#if isOpen}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <div class="modal-backdrop" onclick={onClose} role="button" tabindex="0">
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <div class="modal-card" onclick={(e) => e.stopPropagation()} role="dialog" tabindex="-1">
      <!-- HEADER -->
      <div class="modal-header">
        <div class="header-left">
          <div class="header-icon-wrap">
            <MessageCircle size={20} class="wa-icon" />
          </div>
          <div>
            <h2 class="title">PAKET EKSPOR WHATSAPP PER PEMAIN</h2>
            <p class="subtitle">Kompilasi klip terkompresi 720p ringan (&lt; 16MB) siap kirim ke WhatsApp pemain</p>
          </div>
        </div>

        <button class="btn-close" onclick={onClose}>
          <X size={18} />
        </button>
      </div>

      <!-- BODY -->
      <div class="modal-body">
        <!-- PLAYER SELECTOR -->
        <div class="player-select-section">
          <span class="section-label">Pilih Pemain Futsal:</span>
          <div class="roster-grid">
            {#each ROSTER as r}
              <button
                class="roster-chip"
                class:selected={selectedPlayer === r}
                onclick={() => { selectedPlayer = r; successFilePath = null; statusMessage = ''; }}
              >
                <Users size={13} />
                <span>{r}</span>
              </button>
            {/each}
          </div>
          <div class="wa-target-note">
            {#if selectedPlayerWhatsapp}
              <span class="wa-found">No. WhatsApp terdaftar: <strong>{selectedPlayerWhatsapp}</strong></span>
            {:else}
              <span class="wa-missing">Belum ada No. WhatsApp — isi di menu <strong>Alat Pro → Database Klub</strong>.</span>
            {/if}
          </div>
        </div>

        <!-- TELEMETRY STATS -->
        <div class="telemetry-box">
          <div class="telem-item">
            <Film size={15} class="telem-icon" />
            <div class="telem-data">
              <span class="t-val">{playerClips.length} Momen</span>
              <span class="t-lbl">Total Klip Aksi</span>
            </div>
          </div>

          <div class="telem-item">
            <Clock size={15} class="telem-icon" />
            <div class="telem-data">
              <span class="t-val">{totalDurationSec.toFixed(1)} Detik</span>
              <span class="t-lbl">Durasi Kompilasi</span>
            </div>
          </div>

          <div class="telem-item">
            <HardDrive size={15} class="telem-icon" />
            <div class="telem-data">
              <span class="t-val">~{estimatedMb} MB</span>
              <span class="t-lbl">Estimasi Ukuran File</span>
            </div>
          </div>
        </div>

        <!-- CLIPS LIST PREVIEW -->
        <div class="clips-preview-wrap">
          <span class="preview-title">Daftar Klip yang Akan Digabungkan:</span>
          <div class="clips-list">
            {#each playerClips as clip}
              <div class="clip-row">
                <span class="clip-cat" style="background-color: {clip.color}">{clip.category}</span>
                <span class="clip-name">{clip.title}</span>
                <span class="clip-dur">{(clip.endTime - clip.startTime).toFixed(1)}s</span>
              </div>
            {/each}

            {#if playerClips.length === 0}
              <div class="empty-notice">
                Belum ada klip yang ditandai untuk {selectedPlayer}. Berikan tag pemain pada video terlebih dahulu.
              </div>
            {/if}
          </div>
        </div>

        <label class="wa-check-row">
          <input type="checkbox" bind:checked={includeTelestrationAndVoice} />
          <span>Sertakan Gambar Telestrasi &amp; Suara Pelatih (Voiceover)</span>
        </label>

        <!-- PROGRESS BAR -->
        {#if isExporting}
          <div class="progress-wrap">
            <div class="progress-bar-bg">
              <div class="progress-bar-fill" style="width: {progress}%"></div>
            </div>
            <span class="status-msg">{statusMessage}</span>
          </div>
        {:else if statusMessage}
          <div class="status-box" class:success={successFilePath !== null}>
            {#if successFilePath}
              <CheckCircle2 size={16} />
            {/if}
            <span>{statusMessage}</span>
          </div>
        {/if}
      </div>

      <!-- FOOTER -->
      <div class="modal-footer">
        <button class="btn-cancel" onclick={onClose}>Tutup</button>
        {#if buildWhatsAppChatUrl(selectedPlayerWhatsapp)}
          <button
            type="button"
            class="btn-open-wa"
            onclick={handleOpenWhatsAppChat}
            title="Buka chat WhatsApp langsung ke {selectedPlayerWhatsapp}"
          >
            <ExternalLink size={14} />
            <span>Buka Chat WA</span>
          </button>
        {/if}
        <button
          class="btn-export-wa"
          onclick={exportWhatsAppPackage}
          disabled={isExporting || playerClips.length === 0}
        >
          <MessageCircle size={15} />
          <span>{isExporting ? 'Memproses Video...' : `Ekspor Video WhatsApp untuk ${selectedPlayer}`}</span>
        </button>
      </div>
    </div>
  </div>
{/if}

<style>
  .modal-backdrop {
    position: fixed;
    inset: 0;
    z-index: 999;
    background: rgba(2, 6, 23, 0.85);
    backdrop-filter: blur(8px);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
  }

  .modal-card {
    background: #081224;
    border: 1px solid #1a355d;
    box-shadow: 0 0 32px rgba(16, 185, 129, 0.25);
    border-radius: 14px;
    width: 640px;
    max-width: 95vw;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .modal-header {
    padding: 14px 20px;
    background: linear-gradient(180deg, #0d1e38 0%, #081224 100%);
    border-bottom: 1px solid #1a355d;
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .header-left {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .header-icon-wrap {
    width: 36px;
    height: 36px;
    background: rgba(16, 185, 129, 0.15);
    border: 1px solid #10b981;
    border-radius: 8px;
    display: flex;
    align-items: center;
    justify-content: center;
  }

  :global(.wa-icon) {
    color: #10b981;
  }

  .title {
    margin: 0;
    font-size: 13px;
    font-weight: 800;
    color: #f8fafc;
    letter-spacing: 0.05em;
  }

  .subtitle {
    margin: 2px 0 0 0;
    font-size: 11px;
    color: #94a3b8;
  }

  .btn-close {
    background: transparent;
    border: none;
    color: #64748b;
    cursor: pointer;
    padding: 6px;
    border-radius: 6px;
  }

  .btn-close:hover {
    color: #ef4444;
  }

  /* BODY */
  .modal-body {
    padding: 16px 20px;
    display: flex;
    flex-direction: column;
    gap: 14px;
    overflow-y: auto;
    max-height: 70vh;
  }

  .section-label {
    font-size: 11px;
    font-weight: 700;
    color: #93c5fd;
    margin-bottom: 6px;
    display: block;
  }

  .roster-grid {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .roster-chip {
    display: flex;
    align-items: center;
    gap: 6px;
    background: #0c1a33;
    border: 1px solid #1b365f;
    color: #cbd5e1;
    padding: 6px 12px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 600;
    cursor: pointer;
    transition: all 0.15s;
  }

  .roster-chip:hover {
    border-color: #10b981;
    color: #ffffff;
  }

  .roster-chip.selected {
    background: linear-gradient(135deg, rgba(16, 185, 129, 0.25), rgba(5, 150, 105, 0.35));
    border-color: #10b981;
    color: #34d399;
    font-weight: 700;
  }

  .telemetry-box {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 8px;
    background: #050b14;
    border: 1px solid #1a355d;
    border-radius: 8px;
    padding: 10px;
  }

  .telem-item {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  :global(.telem-icon) {
    color: #38bdf8;
  }

  .telem-data {
    display: flex;
    flex-direction: column;
  }

  .t-val {
    font-size: 13px;
    font-weight: 800;
    color: #ffffff;
  }

  .t-lbl {
    font-size: 10px;
    color: #64748b;
  }

  .clips-preview-wrap {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .preview-title {
    font-size: 10px;
    font-weight: 800;
    color: #64748b;
    text-transform: uppercase;
  }

  .clips-list {
    background: #050b14;
    border: 1px solid #1a355d;
    border-radius: 6px;
    max-height: 140px;
    overflow-y: auto;
    padding: 6px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .clip-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 4px 8px;
    background: #0c1a33;
    border-radius: 4px;
    font-size: 11px;
  }

  .clip-cat {
    font-size: 9px;
    font-weight: 800;
    color: #ffffff;
    padding: 2px 6px;
    border-radius: 3px;
  }

  .clip-name {
    flex: 1;
    margin: 0 8px;
    color: #e2e8f0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .clip-dur {
    font-family: monospace;
    font-size: 10px;
    color: #64748b;
  }

  .empty-notice {
    font-size: 11px;
    color: #64748b;
    text-align: center;
    padding: 16px;
  }

  .wa-check-row {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 11px;
    font-weight: 600;
    color: #cbd5e1;
    cursor: pointer;
  }

  .wa-check-row input {
    accent-color: #10b981;
  }

  .progress-wrap {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .progress-bar-bg {
    height: 6px;
    background: #0f2444;
    border-radius: 3px;
    overflow: hidden;
  }

  .progress-bar-fill {
    height: 100%;
    background: #10b981;
    transition: width 0.2s ease;
  }

  .status-msg {
    font-size: 11px;
    color: #38bdf8;
    text-align: center;
  }

  .status-box {
    display: flex;
    align-items: center;
    gap: 8px;
    background: #0c1a33;
    border: 1px solid #1b365f;
    padding: 8px 12px;
    border-radius: 6px;
    font-size: 11px;
    color: #94a3b8;
  }

  .status-box.success {
    background: rgba(16, 185, 129, 0.15);
    border-color: #10b981;
    color: #34d399;
    font-weight: 700;
  }

  /* FOOTER */
  .modal-footer {
    padding: 12px 20px;
    background: #081224;
    border-top: 1px solid #1a355d;
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 10px;
  }

  .btn-cancel {
    background: transparent;
    border: 1px solid #1e3b68;
    color: #94a3b8;
    padding: 7px 14px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 600;
    cursor: pointer;
  }

  .btn-cancel:hover {
    color: #ffffff;
    background: #142a4d;
  }

  .btn-export-wa {
    display: flex;
    align-items: center;
    gap: 6px;
    background: linear-gradient(135deg, #059669, #047857);
    color: #ffffff;
    border: none;
    padding: 7px 16px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 700;
    cursor: pointer;
    box-shadow: 0 0 12px rgba(16, 185, 129, 0.35);
    transition: all 0.2s;
  }

  .btn-export-wa:hover:not(:disabled) {
    background: linear-gradient(135deg, #047857, #065f46);
    box-shadow: 0 0 16px rgba(16, 185, 129, 0.55);
  }

  .btn-export-wa:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }

  .wa-target-note {
    margin-top: 6px;
    font-size: 10.5px;
  }

  .wa-found {
    color: #34d399;
  }

  .wa-missing {
    color: #94a3b8;
  }

  .btn-open-wa {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    background: #0b2447;
    border: 1px solid #38bdf8;
    color: #e0f2fe;
    padding: 7px 12px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 700;
    cursor: pointer;
  }

  .btn-open-wa:hover {
    background: #0369a1;
  }

  @media (max-width: 560px) {
    .modal-header,
    .modal-footer {
      flex-wrap: wrap;
      padding: 12px 14px;
    }

    .telemetry-box {
      grid-template-columns: 1fr;
    }

    .btn-export-wa {
      width: 100%;
      justify-content: center;
    }
  }
</style>
