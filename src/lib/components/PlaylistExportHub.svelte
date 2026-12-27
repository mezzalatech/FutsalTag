<script lang="ts">
  import { onMount, tick, untrack } from "svelte";
  import { invoke, convertFileSrc } from "@tauri-apps/api/core";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { getHeaderSlotContext } from "$lib/utils/headerSlot";
  import {
    projectStore,
    isTauriDesktop,
  } from "$lib/stores/projectStore.svelte";
  import ClipFilterBar from "$lib/components/ClipFilterBar.svelte";
  import type {
    ExportMode,
    PresentationSlide,
    ResolvedPlaylistClip,
  } from "$lib/types";
  import {
    Play,
    Pause,
    SkipForward,
    SkipBack,
    ArrowRight,
    Film,
    Download,
    Layers,
    Clock,
    FolderCheck,
    CheckCircle2,
    Sparkles,
    FileSpreadsheet,
    Trash2,
    MoveUp,
    MoveDown,
    Settings2,
    Tv,
    Upload,
    FileCode2,
    MonitorPlay,
    Globe,
    Plus,
    Pencil,
    Type,
    Image as ImageIcon,
    Video,
    ChevronDown,
    Volume2,
    VolumeX,
    ArrowUpDown,
  } from "lucide-svelte";
  import {
    CLIP_SORT_OPTIONS,
    compareTagForSort,
    type ClipSortMode,
  } from "$lib/utils/clipSort";
  import { exportInteractiveHtmlStatsReport } from "$lib/export/htmlStatsReport";
  import {
    renderDrawingsToCanvas,
    renderDrawingsToDataUrl,
  } from "$lib/export/telestrationRenderer";
  import { resolveClipHomographyAtTime } from "$lib/pitch/homographyCalibration";
  import {
    renderClipTitleCardDataUrl,
    renderTitleSlideDataUrl,
    renderImageSlideDataUrl,
  } from "$lib/export/slideCardRenderer";
  import {
    getEffectiveFreezeStopsForTag,
    getEffectiveSpeedSegmentsForTag,
    toSpeedSegmentsExportPayload,
    estimateClipRenderedDuration,
    burnAnimatedTelestrationPipe,
    prepareClipAiSilhouetteMasks,
    type FreezeStopExportPayload,
  } from "$lib/export/freezeStops";
  import { buildWatermarkExportPayload } from "$lib/export/watermark";
  import {
    VERTICAL_FRAME_PRESETS,
    drawVerticalFrameCard,
    formatVerticalClipTitle,
    loadImageSafe,
    renderVerticalFrameCardDataUrl,
  } from "$lib/export/verticalFrameRenderer";
  import { hasAnimatedTelestration } from "$lib/tracking/playerTracker";
  import {
    estimateExportSizeMb,
    formatEstimatedSize,
    type ExportAspectRatio,
    type ExportCrfPreset,
    type ExportResolution,
  } from "$lib/export/exportEstimator";
  import {
    exportSportsCodeXml,
    importSportsCodeXml,
    exportNativeXlsxPortable,
    saveTextFilePortable,
    openTextFilePortable,
  } from "$lib/export/interopExporters";

  interface Props {
    onOpenPresentation?: () => void;
  }

  let { onOpenPresentation }: Props = $props();

  interface PreviewTitleCardData {
    matchTitle: string;
    timeLabel: string;
    category: string;
    categoryColor: string;
    clipTitle: string;
    playerLabel?: string;
    labels: string[];
    durationSec: number;
    remainingSec: number;
  }

  function slideToResolvedClip(
    s: Extract<PresentationSlide, { kind: "clip" }>,
  ): ResolvedPlaylistClip {
    const mId = s.matchId || "__active__";
    const matchSrc =
      mId === "__active__"
        ? null
        : projectStore.libraryMatches.find((m) => m.id === mId) || null;
    return {
      key: s.id,
      matchId: mId,
      matchTitle: s.matchTitle || matchSrc?.title || projectStore.videoTitle,
      videoFilePath:
        s.videoFilePath ?? matchSrc?.videoFilePath ?? projectStore.videoFilePath,
      videoSrc: s.videoSrc ?? matchSrc?.videoSrc ?? projectStore.videoSrc,
      chromaFloorConfig: s.chromaFloorConfig ?? matchSrc?.chromaFloorConfig,
      tag: s.tag,
      hasTelestration:
        (s.tag.drawings?.length ?? 0) > 0 ||
        Boolean(s.tag.voiceoverAudioBase64),
      useTelestration: s.showTelestration !== false,
    };
  }

  const activeDeck = $derived(projectStore.activeDeck);
  const filteredClips = $derived(projectStore.getFilteredPlaylistClips());
  let clipSortMode = $state<ClipSortMode>("default");
  const sortedFilteredClips = $derived.by(() =>
    clipSortMode === "default"
      ? filteredClips
      : [...filteredClips].sort((a, b) =>
          compareTagForSort(a, b, clipSortMode),
        ),
  );
  let openSortMenu = $state<null | "clips" | "deck">(null);
  let previewSource = $state<"clips" | "deck">("clips");
  let selectedItemIndex = $state(0);
  let selectedDeckSlideIdx = $state(0);
  const activeDeckSlide = $derived(
    activeDeck.slides[selectedDeckSlideIdx] ?? null,
  );
  const activePreviewNonClipSlide = $derived(
    previewSource === "deck" &&
      activeDeckSlide &&
      activeDeckSlide.kind !== "clip"
      ? activeDeckSlide
      : null,
  );
  const activePreviewClip = $derived(
    previewSource === "deck"
      ? activeDeckSlide?.kind === "clip"
        ? slideToResolvedClip(activeDeckSlide)
        : null
      : (sortedFilteredClips[selectedItemIndex] ??
          sortedFilteredClips[0] ??
          null),
  );
  const activePreviewSrc = $derived(
    activePreviewClip?.videoSrc ?? projectStore.videoSrc,
  );
  const hasMultiMatch = $derived(
    new Set(sortedFilteredClips.map((c) => c.matchId)).size > 1,
  );
  let isPlayingPresentation = $state(false);
  let presentationVideoEl = $state<HTMLVideoElement | null>(null);
  let presentationFrameEl = $state<HTMLDivElement | null>(null);
  let presentationTelCanvasEl = $state<HTMLCanvasElement | null>(null);
  let previewVideoRect = $state({ left: 0, top: 0, width: 0, height: 0 });
  let isPreviewFreezing = $state(false);
  let previewFreezeRemaining = $state(0);
  let previewFreezeDuration = $state(3);
  let previewFreezeStartedMs = 0;
  let isPreviewReplayPass = $state(false);
  let previewFreezeTimer: ReturnType<typeof setInterval> | null = null;
  let activePreviewTitleCard = $state<PreviewTitleCardData | null>(null);
  let previewTitleCardTimer: ReturnType<typeof setInterval> | null = null;
  let previewSlideAdvanceTimer: ReturnType<typeof setTimeout> | null = null;
  let pendingClipAfterTitleCard: ResolvedPlaylistClip | null = null;
  let previewVoiceAudio: HTMLAudioElement | null = null;
  let previewVoicePlayedKey = "";
  let previewTriggeredStopIds = new Set<string>();
  let lastSyncedPreviewKey = "";
  let xmlImportInputEl = $state<HTMLInputElement | undefined>(undefined);
  let wmLogoInputEl = $state<HTMLInputElement | undefined>(undefined);
  let deckImageInputEl = $state<HTMLInputElement | undefined>(undefined);
  let deckVideoInputEl = $state<HTMLInputElement | undefined>(undefined);
  let showSaveVfPreset = $state(false);
  let newVfPresetName = $state("");
  let selectedClipKeys = $state<string[]>([]);

  function handleSaveVfPreset() {
    if (projectStore.saveCustomVerticalFramePreset(newVfPresetName)) {
      newVfPresetName = "";
      showSaveVfPreset = false;
    }
  }
  let showTitleSlideForm = $state(false);
  let newSlideTitle = $state("");
  let newSlideSubtitle = $state("");
  let newSlideBgColor = $state("#0f172a");
  let rightPanelTab = $state<"deck" | "export">("deck");
  const headerSlot = getHeaderSlotContext();
  $effect(() => {
    headerSlot?.set(hubTopBar);
    return () => headerSlot?.clear(hubTopBar);
  });

  let showMoreExportMenu = $state(false);

  const allFilteredChecked = $derived(
    sortedFilteredClips.length > 0 &&
      sortedFilteredClips.every((c) => selectedClipKeys.includes(c.key)),
  );

  function fmtClipClock(sec: number): string {
    const s = Math.max(0, Math.floor(sec));
    const m = Math.floor(s / 60);
    const rem = s % 60;
    return `${String(m).padStart(2, "0")}:${String(rem).padStart(2, "0")}`;
  }

  function toggleClipSelection(key: string) {
    if (selectedClipKeys.includes(key)) {
      selectedClipKeys = selectedClipKeys.filter((k) => k !== key);
    } else {
      selectedClipKeys = [...selectedClipKeys, key];
    }
  }

  function toggleSelectAllFiltered() {
    if (allFilteredChecked) {
      selectedClipKeys = [];
    } else {
      selectedClipKeys = sortedFilteredClips.map((c) => c.key);
    }
  }

  function sendSelectedClipsToDeck() {
    const toAdd =
      selectedClipKeys.length > 0
        ? sortedFilteredClips.filter((c) => selectedClipKeys.includes(c.key))
        : sortedFilteredClips;
    if (toAdd.length === 0) return;
    projectStore.addClipsToActiveDeck(toAdd);
    selectedClipKeys = [];
    exportStatusMessage = `${toAdd.length} klip ditambahkan ke "${activeDeck.title}".`;
  }

  let deckFormMode = $state<null | "create" | "rename" | "delete">(null);
  let deckNameDraft = $state("");
  let deckInputEl = $state<HTMLInputElement | null>(null);

  async function focusDeckInput() {
    await tick();
    deckInputEl?.focus();
    deckInputEl?.select();
  }

  function handleCreateDeck() {
    if (deckFormMode === "create") {
      deckFormMode = null;
      return;
    }
    deckNameDraft = `Presentasi ${projectStore.presentationDecks.length + 1}`;
    deckFormMode = "create";
    focusDeckInput();
  }

  function handleRenameDeck() {
    if (deckFormMode === "rename") {
      deckFormMode = null;
      return;
    }
    deckNameDraft = activeDeck.title;
    deckFormMode = "rename";
    focusDeckInput();
  }

  function handleDeleteDeck() {
    if (projectStore.presentationDecks.length <= 1) return;
    deckFormMode = deckFormMode === "delete" ? null : "delete";
  }

  function submitDeckForm() {
    const clean = deckNameDraft.trim();
    if (!clean) return;
    if (deckFormMode === "create") {
      projectStore.createPresentationDeck(clean);
    } else if (deckFormMode === "rename") {
      projectStore.renamePresentationDeck(activeDeck.id, clean);
    }
    deckFormMode = null;
  }

  function confirmDeleteDeck() {
    projectStore.deletePresentationDeck(activeDeck.id);
    deckFormMode = null;
  }

  function handleAddTitleSlide() {
    if (!newSlideTitle.trim()) return;
    projectStore.addTitleSlideToActiveDeck(
      newSlideTitle,
      newSlideSubtitle,
      newSlideBgColor,
    );
    newSlideTitle = "";
    newSlideSubtitle = "";
    showTitleSlideForm = false;
  }

  function handleDeckImageSelected(e: Event) {
    const file = (e.currentTarget as HTMLInputElement).files?.[0];
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") {
        const title = file.name.replace(/\.[^.]+$/, "") || "Slide Gambar";
        projectStore.addImageSlideToActiveDeck(title, reader.result);
      }
    };
    reader.readAsDataURL(file);
    (e.currentTarget as HTMLInputElement).value = "";
  }

  function probeVideoDuration(src: string): Promise<number> {
    return new Promise((resolve) => {
      const v = document.createElement("video");
      v.preload = "metadata";
      const finish = (dur: number) => {
        v.remove();
        resolve(Number.isFinite(dur) && dur > 0 ? dur : 15);
      };
      v.onloadedmetadata = () => finish(v.duration);
      v.onerror = () => finish(15);
      setTimeout(() => finish(15), 2000);
      v.src = src;
    });
  }

  async function handleAddDeckVideoClick() {
    if (isTauriDesktop()) {
      try {
        const { open } = await import("@tauri-apps/plugin-dialog");
        const chosen = await open({
          title: "Pilih Video Sisipan MP4 / MOV",
          multiple: false,
          filters: [
            { name: "Video", extensions: ["mp4", "mov", "mkv", "webm"] },
          ],
        });
        if (typeof chosen === "string" && chosen) {
          const src = convertFileSrc(chosen);
          const dur = await probeVideoDuration(src);
          const name =
            chosen
              .split(/[\\/]/)
              .pop()
              ?.replace(/\.[^.]+$/, "") || "Video Sisipan";
          projectStore.addExternalVideoSlideToActiveDeck(
            name,
            chosen,
            src,
            dur,
          );
        }
      } catch (err: any) {
        exportStatusMessage = `Gagal memuat video sisipan: ${err?.message || err}`;
      }
    } else {
      deckVideoInputEl?.click();
    }
  }

  async function handleDeckVideoInputSelected(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    const src = URL.createObjectURL(file);
    const dur = await probeVideoDuration(src);
    const name = file.name.replace(/\.[^.]+$/, "") || "Video Sisipan";
    projectStore.addExternalVideoSlideToActiveDeck(name, null, src, dur);
    input.value = "";
  }

  function handleOpenPresentationFromDeck() {
    if (activeDeck.slides.length > 0) {
      projectStore.presentationSlides = activeDeck.slides;
    } else if (sortedFilteredClips.length > 0) {
      projectStore.presentationSlides = sortedFilteredClips.map((c, idx) => ({
        id: `pres-${idx}-${c.key}`,
        kind: "clip",
        title: c.tag.title,
        tag: c.tag,
        matchId: c.matchId,
        matchTitle: c.matchTitle,
        videoFilePath: c.videoFilePath,
        videoSrc: c.videoSrc,
        chromaFloorConfig: c.chromaFloorConfig,
        showTelestration: c.useTelestration,
      }));
    }
    onOpenPresentation?.();
  }

  async function handleExportHtmlStats() {
    if (projectStore.tags.length === 0) {
      exportStatusMessage =
        "Belum ada klip momen untuk diekspor ke Laporan HTML.";
      return;
    }
    try {
      const saved = await exportInteractiveHtmlStatsReport({
        matchTitle: projectStore.videoTitle,
        competition: projectStore.competitionName,
        durationSec: projectStore.duration,
        tags: projectStore.tags,
        roster: projectStore.roster,
        clubLogoDataUrl: projectStore.clubLogoDataUrl,
        formatMatchClock: (s) => projectStore.formatMatchClock(s),
      });
      if (saved) {
        exportSuccessPath = saved;
        exportStatusMessage = `Statistik HTML Mobile interaktif disimpan ke: ${saved}`;
      }
    } catch (err: any) {
      exportStatusMessage = `Gagal ekspor HTML: ${err?.message || err}`;
    }
  }

  function handleWmLogoSelected(e: Event) {
    const file = (e.currentTarget as HTMLInputElement).files?.[0];
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") {
        projectStore.clubLogoDataUrl = reader.result;
        projectStore.watermarkConfig = {
          ...projectStore.watermarkConfig,
          enabled: true,
        };
        projectStore.markDirty();
      }
    };
    reader.readAsDataURL(file);
  }

  // Export Settings State
  let exportMode = $state<ExportMode>("merged_video");
  let outputResolution = $state<ExportResolution>("1080p");
  let outputAspectRatio = $state<ExportAspectRatio>("16:9");
  let outputCrf = $state<ExportCrfPreset>(23);
  let verticalPreviewCanvas = $state<HTMLCanvasElement | null>(null);
  let verticalLogoInputEl = $state<HTMLInputElement | undefined>(undefined);
  let cachedVerticalLogoImg = $state<HTMLImageElement | null>(null);
  let cachedVerticalLogoSrc = "";

  $effect(() => {
    const vf = projectStore.verticalFrameConfig;
    const src = vf.showLogo ? vf.customLogoDataUrl || projectStore.clubLogoDataUrl || "" : "";
    if (src === cachedVerticalLogoSrc) return;
    cachedVerticalLogoSrc = src;
    if (!src) {
      cachedVerticalLogoImg = null;
      return;
    }
    let cancelled = false;
    loadImageSafe(src).then((img) => {
      if (!cancelled && cachedVerticalLogoSrc === src) {
        cachedVerticalLogoImg = img;
      }
    });
    return () => {
      cancelled = true;
    };
  });

  $effect(() => {
    if (outputAspectRatio !== "9:16" || !verticalPreviewCanvas) return;
    const ctx = verticalPreviewCanvas.getContext("2d");
    if (!ctx) return;
    const cfg = projectStore.verticalFrameConfig;
    const previewTitle = formatVerticalClipTitle(
      activePreviewClip?.tag.title ||
        activePreviewClip?.tag.category ||
        "INDIVIDUAL ATTACKING ACTION",
    );
    drawVerticalFrameCard(
      ctx,
      verticalPreviewCanvas.width,
      verticalPreviewCanvas.height,
      cfg,
      {
        clipTitle: previewTitle,
        logoImg: cachedVerticalLogoImg,
        includeSampleVideo: true,
      },
    );
  });

  function handleVerticalLogoSelected(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") {
        projectStore.updateVerticalFrameConfig({
          customLogoDataUrl: reader.result,
          showLogo: true,
        });
      }
    };
    reader.readAsDataURL(file);
    input.value = "";
  }
  let isExporting = $state(false);
  let isExportCancelled = $state(false);
  let exportProgress = $state(0);
  let exportStatusMessage = $state("");
  let exportSuccessPath = $state<string | null>(null);

  async function handleCancelExport() {
    if (!isExporting || isExportCancelled) return;
    isExportCancelled = true;
    exportStatusMessage = "Membatalkan proses render...";
    if (isTauriDesktop()) {
      await invoke("cancel_active_ffmpeg_export").catch(() => {});
    }
  }

  const totalEstimatedDurationSec = $derived.by(() => {
    return sortedFilteredClips.reduce((sum, c) => {
      return sum + estimateClipRenderedDuration(c.tag, c.useTelestration);
    }, 0);
  });

  const estimatedTotalSizeText = $derived(
    formatEstimatedSize(
      estimateExportSizeMb(
        totalEstimatedDurationSec,
        outputResolution,
        outputCrf,
        outputAspectRatio,
      ),
    ),
  );

  onMount(() => {
    if (isTauriDesktop() && projectStore.libraryMatches.length === 0) {
      projectStore.scanMatchLibrary();
    }
  });

  $effect(() => {
    if (sortedFilteredClips.length === 0) {
      selectedItemIndex = 0;
    } else if (selectedItemIndex >= sortedFilteredClips.length) {
      selectedItemIndex = sortedFilteredClips.length - 1;
    }
  });

  $effect(() => {
    if (activeDeck.slides.length === 0) {
      selectedDeckSlideIdx = 0;
      if (previewSource === "deck") {
        previewSource = "clips";
      }
    } else if (selectedDeckSlideIdx >= activeDeck.slides.length) {
      selectedDeckSlideIdx = activeDeck.slides.length - 1;
    }
  });

  function cleanupPreviewMedia() {
    if (previewFreezeTimer) {
      clearInterval(previewFreezeTimer);
      previewFreezeTimer = null;
    }
    if (previewTitleCardTimer) {
      clearInterval(previewTitleCardTimer);
      previewTitleCardTimer = null;
    }
    if (previewSlideAdvanceTimer) {
      clearTimeout(previewSlideAdvanceTimer);
      previewSlideAdvanceTimer = null;
    }
    if (previewVoiceAudio) {
      previewVoiceAudio.pause();
      previewVoiceAudio = null;
    }
    pendingClipAfterTitleCard = null;
    activePreviewTitleCard = null;
    isPreviewFreezing = false;
    previewFreezeRemaining = 0;
    previewFreezeStartedMs = 0;
    isPreviewReplayPass = false;
  }

  function syncPresentationCanvasSize() {
    if (!presentationFrameEl) return;
    const cw = presentationFrameEl.clientWidth;
    const ch = presentationFrameEl.clientHeight;
    if (cw <= 0 || ch <= 0) return;

    let offsetX = 0;
    let offsetY = 0;
    let renderW = cw;
    let renderH = ch;

    if (
      presentationVideoEl &&
      presentationVideoEl.videoWidth > 0 &&
      presentationVideoEl.videoHeight > 0
    ) {
      const containerAspect = cw / ch;
      const videoAspect =
        presentationVideoEl.videoWidth / presentationVideoEl.videoHeight;
      if (videoAspect > containerAspect) {
        renderW = cw;
        renderH = cw / videoAspect;
        offsetY = (ch - renderH) / 2;
      } else {
        renderH = ch;
        renderW = ch * videoAspect;
        offsetX = (cw - renderW) / 2;
      }
    }

    previewVideoRect = { left: offsetX, top: offsetY, width: renderW, height: renderH };
    if (!presentationTelCanvasEl) return;

    const dpr = window.devicePixelRatio || 1;
    presentationTelCanvasEl.width = Math.max(1, Math.round(renderW * dpr));
    presentationTelCanvasEl.height = Math.max(1, Math.round(renderH * dpr));
    presentationTelCanvasEl.style.left = `${offsetX}px`;
    presentationTelCanvasEl.style.top = `${offsetY}px`;
    presentationTelCanvasEl.style.width = `${renderW}px`;
    presentationTelCanvasEl.style.height = `${renderH}px`;
  }

  function drawPresentationOverlay() {
    if (!presentationTelCanvasEl) return;
    const ctx = presentationTelCanvasEl.getContext("2d");
    if (!ctx) return;
    const dpr = window.devicePixelRatio || 1;
    const w = presentationTelCanvasEl.width / dpr;
    const h = presentationTelCanvasEl.height / dpr;

    ctx.save();
    ctx.clearRect(
      0,
      0,
      presentationTelCanvasEl.width,
      presentationTelCanvasEl.height,
    );
    ctx.scale(dpr, dpr);

    const clip = activePreviewClip;
    if (
      clip &&
      clip.useTelestration &&
      !isPreviewReplayPass &&
      clip.tag.drawings &&
      clip.tag.drawings.length > 0
    ) {
      const ct = presentationVideoEl
        ? presentationVideoEl.currentTime
        : clip.tag.startTime;
      renderDrawingsToCanvas(ctx, clip.tag.drawings, w, h, ct, {
        videoEl: presentationVideoEl,
        homographyResult: resolveClipHomographyAtTime(clip.tag, ct),
        courtCalibrationFrames: clip.tag.courtCalibrationFrames ?? null,
        courtCalibrationAnchorTime: clip.tag.courtCalibrationAnchorTime ?? null,
        chromaConfig: clip.chromaFloorConfig ?? projectStore.chromaFloorConfig,
        clipStartTime: clip.tag.startTime,
        clipEndTime: clip.tag.endTime,
        subtitleText: clip.tag.voiceoverTranscript,
        subtitleCues: clip.tag.subtitleCues,
        burnSubtitle: clip.tag.burnSubtitle,
        isPaused: !isPlayingPresentation && !isPreviewFreezing,
        isRealtimePlayback: isPlayingPresentation,
        animElapsedSec: isPreviewFreezing
          ? Math.max(
              0.05,
              previewFreezeStartedMs > 0
                ? (performance.now() - previewFreezeStartedMs) / 1000
                : previewFreezeDuration - previewFreezeRemaining,
            )
          : undefined,
      });
    }
    ctx.restore();
  }

  function playPreviewVoiceover(clip: ResolvedPlaylistClip) {
    if (!clip.useTelestration || !clip.tag.voiceoverAudioBase64) return;
    if (previewVoicePlayedKey === clip.key) return;
    previewVoicePlayedKey = clip.key;
    try {
      previewVoiceAudio = new Audio(clip.tag.voiceoverAudioBase64);
      previewVoiceAudio.play().catch(() => {});
    } catch {
      previewVoiceAudio = null;
    }
  }

  function resumePreviewFromFreeze() {
    if (previewFreezeTimer) {
      clearInterval(previewFreezeTimer);
      previewFreezeTimer = null;
    }
    isPreviewFreezing = false;
    previewFreezeStartedMs = 0;
    if (presentationVideoEl) {
      presentationVideoEl.play().catch(() => {});
      isPlayingPresentation = true;
    }
  }

  $effect(() => {
    const clip = activePreviewClip;
    const frameEl = presentationFrameEl;
    const canvasEl = presentationTelCanvasEl;
    if (!clip || !frameEl || !canvasEl) return;

    const needsRaf = isPlayingPresentation || isPreviewFreezing;
    const _overlayDeps = `${clip.key}|${clip.useTelestration}|${clip.tag.drawings?.length ?? 0}|${isPreviewReplayPass}`;
    void _overlayDeps;

    let active = true;
    let rafId: number | null = null;

    if (clip.key !== lastSyncedPreviewKey) {
      lastSyncedPreviewKey = clip.key;
      untrack(() => {
        cleanupPreviewMedia();
        previewTriggeredStopIds.clear();
        previewVoicePlayedKey = "";
        if (presentationVideoEl && !isPlayingPresentation) {
          const seekStart = () => {
            if (!presentationVideoEl) return;
            presentationVideoEl.currentTime = clip.tag.startTime;
            syncPresentationCanvasSize();
            drawPresentationOverlay();
          };
          if (presentationVideoEl.readyState < 1) {
            presentationVideoEl.addEventListener("loadedmetadata", seekStart, {
              once: true,
            });
          } else {
            seekStart();
          }
        }
      });
    }

    syncPresentationCanvasSize();
    drawPresentationOverlay();
    const ro = new ResizeObserver(() => {
      if (active) {
        syncPresentationCanvasSize();
        drawPresentationOverlay();
      }
    });
    ro.observe(frameEl);

    if (needsRaf) {
      const loop = () => {
        if (!active) return;
        drawPresentationOverlay();
        rafId = requestAnimationFrame(loop);
      };
      rafId = requestAnimationFrame(loop);
    }

    return () => {
      active = false;
      ro.disconnect();
      if (rafId !== null) cancelAnimationFrame(rafId);
    };
  });

  $effect(() => {
    return () => {
      cleanupPreviewMedia();
    };
  });

  function startClipVideoPlayback(clip: ResolvedPlaylistClip) {
    if (!presentationVideoEl) return;
    const seekAndPlay = () => {
      if (!presentationVideoEl) return;
      syncPresentationCanvasSize();
      presentationVideoEl.currentTime = clip.tag.startTime;
      presentationVideoEl.playbackRate = 1.0;
      presentationVideoEl.play().catch(() => {});
      isPlayingPresentation = true;
      const stops = clip.useTelestration
        ? getEffectiveFreezeStopsForTag(clip.tag, clip.tag.pauseDuration ?? 3.0)
        : [];
      if (stops.length === 0) {
        playPreviewVoiceover(clip);
      }
    };
    if (presentationVideoEl.readyState < 1) {
      presentationVideoEl.addEventListener("loadedmetadata", seekAndPlay, {
        once: true,
      });
    } else {
      seekAndPlay();
    }
  }

  function skipPreviewTitleCard() {
    if (previewTitleCardTimer) {
      clearInterval(previewTitleCardTimer);
      previewTitleCardTimer = null;
    }
    const nextClip = pendingClipAfterTitleCard;
    pendingClipAfterTitleCard = null;
    activePreviewTitleCard = null;
    if (nextClip) {
      startClipVideoPlayback(nextClip);
    } else {
      isPlayingPresentation = false;
    }
  }

  function playClipWithOptionalTitleCard(
    clip: ResolvedPlaylistClip,
    forceTitleCard = false,
    isExternalVideo = false,
  ) {
    const showCard =
      (forceTitleCard || activeDeck.showTitleCardBeforeClip) &&
      !isExternalVideo;
    if (showCard) {
      const dur = Math.max(0.5, activeDeck.titleCardDurationSec || 2.0);
      if (presentationVideoEl) {
        presentationVideoEl.pause();
        const prepareStart = () => {
          if (presentationVideoEl) {
            presentationVideoEl.currentTime = clip.tag.startTime;
            syncPresentationCanvasSize();
          }
        };
        if (presentationVideoEl.readyState >= 1) prepareStart();
        else
          presentationVideoEl.addEventListener("loadedmetadata", prepareStart, {
            once: true,
          });
      }
      pendingClipAfterTitleCard = clip;
      activePreviewTitleCard = {
        matchTitle: clip.matchTitle,
        timeLabel: projectStore.formatMatchClock(clip.tag.startTime),
        category: clip.tag.category,
        categoryColor: clip.tag.color,
        clipTitle: clip.tag.title,
        playerLabel: clip.tag.playerLabel,
        labels: (clip.tag.labels ?? []).map((l) => l.name),
        durationSec: dur,
        remainingSec: dur,
      };
      isPlayingPresentation = true;
      if (previewTitleCardTimer) clearInterval(previewTitleCardTimer);
      previewTitleCardTimer = setInterval(() => {
        if (!activePreviewTitleCard) {
          skipPreviewTitleCard();
          return;
        }
        const rem = activePreviewTitleCard.remainingSec - 0.1;
        if (rem <= 0) {
          skipPreviewTitleCard();
        } else {
          activePreviewTitleCard = {
            ...activePreviewTitleCard,
            remainingSec: rem,
          };
        }
      }, 100);
      return;
    }
    startClipVideoPlayback(clip);
  }

  async function playPresentationItem(idx: number) {
    if (
      sortedFilteredClips.length === 0 ||
      idx < 0 ||
      idx >= sortedFilteredClips.length
    )
      return;
    cleanupPreviewMedia();
    previewSource = "clips";
    previewTriggeredStopIds.clear();
    previewVoicePlayedKey = "";
    selectedItemIndex = idx;
    const clip = sortedFilteredClips[idx];
    lastSyncedPreviewKey = clip.key;
    await tick();
    syncPresentationCanvasSize();
    playClipWithOptionalTitleCard(clip, false, false);
  }

  async function playDeckSlide(idx: number, forceTitleCard = false) {
    if (
      activeDeck.slides.length === 0 ||
      idx < 0 ||
      idx >= activeDeck.slides.length
    )
      return;
    cleanupPreviewMedia();
    previewSource = "deck";
    selectedDeckSlideIdx = idx;
    previewTriggeredStopIds.clear();
    previewVoicePlayedKey = "";
    const slide = activeDeck.slides[idx];
    if (slide.kind === "clip") {
      const clip = slideToResolvedClip(slide);
      lastSyncedPreviewKey = clip.key;
      await tick();
      syncPresentationCanvasSize();
      playClipWithOptionalTitleCard(
        clip,
        forceTitleCard,
        slide.id.startsWith("extvid-"),
      );
    } else {
      if (presentationVideoEl) presentationVideoEl.pause();
      isPlayingPresentation = true;
      const slideMs = slide.kind === "image" ? 3500 : 3000;
      previewSlideAdvanceTimer = setTimeout(() => {
        if (idx + 1 < activeDeck.slides.length) {
          playDeckSlide(idx + 1);
        } else {
          isPlayingPresentation = false;
        }
      }, slideMs);
    }
  }

  $effect(() => {
    const vol = projectStore.videoVolume;
    const muted = projectStore.videoMuted;
    if (presentationVideoEl) {
      presentationVideoEl.volume = vol;
      presentationVideoEl.muted = muted;
    }
  });

  function handlePresentationTimeUpdate() {
    if (!presentationVideoEl) return;
    const clip = activePreviewClip;
    if (!clip || activePreviewTitleCard) return;

    const ct = presentationVideoEl.currentTime;
    const speedSegs = getEffectiveSpeedSegmentsForTag(clip.tag);
    if (
      speedSegs.length > 0 &&
      !presentationVideoEl.paused &&
      !isPreviewFreezing
    ) {
      const hit = speedSegs.find((s) => ct >= s.startTime && ct < s.endTime);
      const nextRate = hit ? hit.rate : 1.0;
      if (Math.abs(presentationVideoEl.playbackRate - nextRate) > 0.01) {
        presentationVideoEl.playbackRate = nextRate;
      }
    } else if (Math.abs(presentationVideoEl.playbackRate - 1.0) > 0.01) {
      presentationVideoEl.playbackRate = 1.0;
    }

    if (
      clip.useTelestration &&
      !isPreviewFreezing &&
      !isPreviewReplayPass &&
      !presentationVideoEl.paused &&
      clip.tag.drawings &&
      clip.tag.drawings.length > 0
    ) {
      const stops = getEffectiveFreezeStopsForTag(
        clip.tag,
        clip.tag.pauseDuration ?? 3.0,
      );
      const hitStop = stops.find(
        (s) =>
          !previewTriggeredStopIds.has(s.id) &&
          s.time >= clip.tag.startTime - 0.1 &&
          s.time <= clip.tag.endTime + 0.1 &&
          ct >= s.time &&
          ct < s.time + 0.35,
      );
      if (hitStop) {
        previewTriggeredStopIds.add(hitStop.id);
        presentationVideoEl.pause();
        presentationVideoEl.currentTime = hitStop.time;
        isPlayingPresentation = false;
        isPreviewFreezing = true;
        previewFreezeDuration = Math.max(0.2, hitStop.duration);
        previewFreezeRemaining = previewFreezeDuration;
        previewFreezeStartedMs = performance.now();
        playPreviewVoiceover(clip);
        if (previewFreezeTimer) clearInterval(previewFreezeTimer);
        previewFreezeTimer = setInterval(() => {
          previewFreezeRemaining -= 0.1;
          if (previewFreezeRemaining <= 0) {
            resumePreviewFromFreeze();
          }
        }, 100);
        return;
      }
    }

    if (!isPreviewFreezing && ct >= clip.tag.endTime) {
      presentationVideoEl.playbackRate = 1.0;
      if (
        clip.useTelestration &&
        clip.tag.appendCleanReplay &&
        !isPreviewReplayPass
      ) {
        isPreviewReplayPass = true;
        presentationVideoEl.currentTime = clip.tag.startTime;
        return;
      }
      isPreviewReplayPass = false;
      if (previewSource === "deck") {
        if (selectedDeckSlideIdx + 1 < activeDeck.slides.length) {
          playDeckSlide(selectedDeckSlideIdx + 1);
        } else {
          presentationVideoEl.pause();
          isPlayingPresentation = false;
          selectedDeckSlideIdx = 0;
        }
      } else if (selectedItemIndex + 1 < sortedFilteredClips.length) {
        playPresentationItem(selectedItemIndex + 1);
      } else {
        presentationVideoEl.pause();
        isPlayingPresentation = false;
        selectedItemIndex = 0;
      }
    }
  }

  function moveItem(index: number, direction: "up" | "down") {
    projectStore.moveFilteredClip(
      sortedFilteredClips.map((c) => c.key),
      index,
      direction === "up" ? -1 : 1,
    );
    clipSortMode = "default";
  }

  function removeItem(index: number) {
    const clip = sortedFilteredClips[index];
    if (clip) projectStore.excludeFilteredClip(clip.key);
  }

  // Trigger Native / Web Export
  async function triggerExport() {
    const useDeckSource = activeDeck.slides.length > 0;
    const sourceSlides: PresentationSlide[] = useDeckSource
      ? activeDeck.slides
      : sortedFilteredClips.map((c) => ({
          id: `flt-${c.key}`,
          kind: "clip" as const,
          title: c.tag.title,
          tag: c.tag,
          matchId: c.matchId,
          matchTitle: c.matchTitle,
          videoFilePath: c.videoFilePath,
          videoSrc: c.videoSrc,
          chromaFloorConfig: c.chromaFloorConfig,
          showTelestration: c.useTelestration,
        }));

    if (sourceSlides.length === 0) {
      exportStatusMessage =
        "Tidak ada klip atau slide untuk diekspor. Tambahkan ke Presentasi atau sesuaikan filter.";
      return;
    }

    const clipSlides = sourceSlides.filter(
      (s): s is Extract<PresentationSlide, { kind: "clip" }> =>
        s.kind === "clip",
    );

    isExporting = true;
    isExportCancelled = false;
    exportProgress = 5;
    exportStatusMessage = "Menyiapkan klip dan parameter render FFmpeg...";
    exportSuccessPath = null;
    let unlistenProgress: UnlistenFn | null = null;
    let itemProgressBase = 5;
    let itemProgressSpan = 10;
    let itemExpectedDurSec = 10;
    let currentStepLabel = exportStatusMessage;

    const yieldToUi = () => new Promise<void>((r) => setTimeout(r, 0));
    const assertNotCancelled = () => {
      if (isExportCancelled) {
        throw new Error("Ekspor dibatalkan oleh pengguna.");
      }
    };

    const targetHeight =
      outputResolution === "2160p"
        ? 2160
        : outputResolution === "720p"
          ? 720
          : 1080;
    const baseW =
      targetHeight === 2160 ? 3840 : targetHeight === 720 ? 1280 : 1920;
    const stillW = outputAspectRatio === "9:16" ? targetHeight : baseW;
    const stillH = outputAspectRatio === "9:16" ? baseW : targetHeight;
    const renderW = baseW;
    const renderH = targetHeight;
    const animW = Math.min(renderW, 1920);
    const animH = Math.min(renderH, 1080);

    try {
      const isAbsPath = (p: string | null | undefined) =>
        Boolean(p && (p.startsWith("/") || /^[A-Za-z]:[\\/]/.test(p)));

      if (isTauriDesktop()) {
        await invoke("reset_ffmpeg_cancel_flag").catch(() => {});
        unlistenProgress = await listen<{ out_time_sec: number }>(
          "ffmpeg-render-progress",
          (ev) => {
            if (!isExporting || isExportCancelled) return;
            const t = ev.payload?.out_time_sec ?? -1;
            if (t >= 0) {
              const frac = Math.min(0.96, t / Math.max(1, itemExpectedDurSec));
              const nextPct = Math.min(
                99,
                Math.floor(itemProgressBase + frac * itemProgressSpan),
              );
              if (nextPct > exportProgress) {
                exportProgress = nextPct;
              }
              exportStatusMessage = `${currentStepLabel} (${t.toFixed(1)}s / ${itemExpectedDurSec.toFixed(1)}s)`;
            }
          },
        );

        const resolvedClipsForCheck = clipSlides.map(slideToResolvedClip);
        const missingVideo = resolvedClipsForCheck.find(
          (c) => !isAbsPath(c.videoFilePath),
        );
        if (missingVideo) {
          throw new Error(
            `Path video absolut tidak ditemukan untuk "${missingVideo.matchTitle}". Simpan ulang proyek dengan video terbuka di Hub Proyek.`,
          );
        }

        const { open, save } = await import("@tauri-apps/plugin-dialog");
        const clips = resolvedClipsForCheck;
        const watermarkPayload = await buildWatermarkExportPayload(
          projectStore.clubLogoDataUrl,
          projectStore.watermarkConfig,
        );

        const renderClipToPath = async (
          clip: ResolvedPlaylistClip,
          outPath: string,
        ) => {
          const tag = clip.tag;
          const inputPath = clip.videoFilePath!;
          const chromaConfig =
            clip.chromaFloorConfig ?? projectStore.chromaFloorConfig;
          const useTel = clip.useTelestration;
          const drawings = useTel ? tag.drawings || [] : [];
          const hasDrawings = drawings.length > 0;
          const hasVoice = useTel && Boolean(tag.voiceoverAudioBase64);
          const hasSubtitle =
            useTel &&
            Boolean(
              tag.burnSubtitle &&
                (tag.voiceoverTranscript?.trim() ||
                  (tag.subtitleCues?.length ?? 0) > 0),
            );
          const effectiveStops = useTel
            ? getEffectiveFreezeStopsForTag(tag, tag.pauseDuration ?? 3.0)
            : [];
          const appendCleanReplay = useTel && Boolean(tag.appendCleanReplay);
          const clipDur = Math.max(0.2, tag.endTime - tag.startTime);
          const freezeSec =
            effectiveStops[0]?.time ??
            tag.freezeTimestamp ??
            (tag.startTime + tag.endTime) / 2;
          const cameraZoomEl = drawings.find((d) => d.cameraZoomTarget);
          const cameraZoomTuple: [number, number, number] | null =
            cameraZoomEl?.cameraZoomTarget
              ? [
                  cameraZoomEl.cameraZoomTarget.x,
                  cameraZoomEl.cameraZoomTarget.y,
                  cameraZoomEl.cameraZoomTarget.scale,
                ]
              : null;

          const isAnimated =
            hasDrawings &&
            (hasAnimatedTelestration(
              drawings,
              tag.startTime,
              tag.endTime,
              tag.courtCalibrationFrames,
            ) ||
              effectiveStops.length === 0);
          const overlayFps = clipDur <= 15 ? 25 : 20;
          const silCtx = hasDrawings
            ? await prepareClipAiSilhouetteMasks({
                inputPath,
                startTime: tag.startTime,
                endTime: tag.endTime,
                drawings,
                chromaConfig,
                isAnimated,
                overlayFps,
                freezeStops: effectiveStops,
                hasCourtPanning: (tag.courtCalibrationFrames?.length ?? 0) > 1,
                isCancelled: () => isExportCancelled,
                onStatus: (m) => {
                  exportStatusMessage = `${currentStepLabel} — ${m}`;
                },
              })
            : { getMaskAtTime: () => null, maskCount: 0 };

          const freezeStopsPayload: FreezeStopExportPayload[] =
            effectiveStops.map((st) => ({
              time: st.time,
              duration: st.duration,
              overlay_base64:
                hasDrawings || hasSubtitle
                  ? renderDrawingsToDataUrl(
                      drawings,
                      renderW,
                      renderH,
                      st.time,
                      {
                        homographyResult: resolveClipHomographyAtTime(
                          tag,
                          st.time,
                        ),
                        courtCalibrationFrames:
                          tag.courtCalibrationFrames ?? null,
                        courtCalibrationAnchorTime:
                          tag.courtCalibrationAnchorTime ?? null,
                        chromaConfig,
                        silhouetteMask: silCtx.getMaskAtTime(st.time),
                        clipStartTime: tag.startTime,
                        clipEndTime: tag.endTime,
                        subtitleText: tag.voiceoverTranscript,
                        subtitleCues: tag.subtitleCues,
                        burnSubtitle: tag.burnSubtitle,
                        animElapsedSec: 1.0,
                      },
                    ) || null
                  : null,
            }));

          const speedSegmentsPayload = toSpeedSegmentsExportPayload(tag);
          const hasSpeeds = speedSegmentsPayload.length > 0;
          const needsFormatPass =
            outputAspectRatio === "9:16" || outputCrf !== 23;
          const needsBurnPass =
            isAnimated ||
            hasDrawings ||
            hasVoice ||
            hasSubtitle ||
            freezeStopsPayload.length > 0 ||
            hasSpeeds ||
            appendCleanReplay;
          const useVerticalCard =
            outputAspectRatio === "9:16" &&
            projectStore.verticalFrameConfig.mode === "pro-card";
          const passWatermark =
            (needsBurnPass && needsFormatPass) || useVerticalCard
              ? null
              : watermarkPayload;
          let verticalFramePayload: {
            frame_base64: string;
            video_y: number;
            video_h: number;
            video_fit: string;
            focus_x: number;
            focus_points: [number, number][];
          } | null = null;
          if (useVerticalCard) {
            const card = await renderVerticalFrameCardDataUrl({
              width: stillW,
              height: stillH,
              config: projectStore.verticalFrameConfig,
              clipTitle: formatVerticalClipTitle(
                tag.title || tag.category || clip.matchTitle || "",
              ),
              fallbackClubLogoDataUrl: projectStore.clubLogoDataUrl,
              drawings,
              startTime: tag.startTime,
              endTime: tag.endTime,
              freezeStops: effectiveStops,
            });
            verticalFramePayload = {
              frame_base64: card.framePngBase64,
              video_y: card.videoY,
              video_h: card.videoH,
              video_fit: card.videoFit,
              focus_x: card.focusX,
              focus_points: card.focusPoints,
            };
          }

          let burnOutputPath = outPath;
          if (needsBurnPass && needsFormatPass) {
            const tmp = await invoke<string>("get_temp_dir");
            const tSep = tmp.endsWith("/") || tmp.endsWith("\\") ? "" : "/";
            burnOutputPath = `${tmp}${tSep}futsaltag_fmt_${Date.now()}_${Math.random().toString(36).slice(2, 6)}.mp4`;
          }

          if (isAnimated) {
            await burnAnimatedTelestrationPipe({
              inputPath,
              outputPath: burnOutputPath,
              startSec: tag.startTime,
              durationSec: clipDur,
              overlayWidth: animW,
              overlayHeight: animH,
              overlayFps,
              targetHeight,
              freezeSec,
              pauseDuration: effectiveStops[0]?.duration ?? 0,
              freezeOverlayBase64:
                freezeStopsPayload[0]?.overlay_base64 ?? null,
              cameraZoom: cameraZoomTuple,
              voiceoverBase64: useTel ? tag.voiceoverAudioBase64 || null : null,
              freezeStops:
                freezeStopsPayload.length > 0 ? freezeStopsPayload : null,
              appendCleanReplay,
              speedSegments:
                speedSegmentsPayload.length > 0 ? speedSegmentsPayload : null,
              watermark: passWatermark,
              tag: {
                startTime: tag.startTime,
                endTime: tag.endTime,
                drawings,
                voiceoverTranscript: tag.voiceoverTranscript,
                subtitleCues: tag.subtitleCues,
                burnSubtitle: tag.burnSubtitle,
                courtCalibrationPoints: tag.courtCalibrationPoints,
                courtCalibrationFrames: tag.courtCalibrationFrames,
                courtCalibrationAnchorTime: tag.courtCalibrationAnchorTime,
              },
              chromaConfig,
              getSilhouetteMaskAtTime: silCtx.getMaskAtTime,
              isCancelled: () => isExportCancelled,
              onProgress: async (fi, totalFrames) => {
                if (fi % 4 === 0) {
                  exportStatusMessage = `${currentStepLabel} (frame overlay ${fi + 1}/${totalFrames})`;
                  await yieldToUi();
                }
              },
            });
          } else if (needsBurnPass) {
            await invoke<string>("burn_telestration_clip_ffmpeg", {
              inputPath,
              outputPath: burnOutputPath,
              startSec: tag.startTime,
              durationSec: clipDur,
              freezeSec,
              pauseDuration: effectiveStops[0]?.duration ?? 0,
              overlayBase64: freezeStopsPayload[0]?.overlay_base64 ?? null,
              voiceoverBase64: useTel ? tag.voiceoverAudioBase64 || null : null,
              targetHeight,
              cameraZoom: cameraZoomTuple,
              freezeStops:
                freezeStopsPayload.length > 0 ? freezeStopsPayload : null,
              appendCleanReplay,
              speedSegments:
                speedSegmentsPayload.length > 0 ? speedSegmentsPayload : null,
              watermark: passWatermark,
            });
          } else if (needsFormatPass) {
            await invoke<string>("export_formatted_clip_ffmpeg", {
              inputPath,
              outputPath: outPath,
              startSec: tag.startTime,
              durationSec: clipDur,
              targetHeight,
              crf: outputCrf,
              vertical9x16: outputAspectRatio === "9:16",
              watermark: useVerticalCard ? null : watermarkPayload,
              verticalFrame: verticalFramePayload,
            });
          } else {
            await invoke<string>("render_video_clip_ffmpeg", {
              inputPath,
              outputPath: outPath,
              startSec: tag.startTime,
              durationSec: clipDur,
              fastCopy: exportMode !== "merged_video",
              targetHeight,
              watermark: watermarkPayload,
            });
          }

          if (needsBurnPass && needsFormatPass) {
            await invoke<string>("export_formatted_clip_ffmpeg", {
              inputPath: burnOutputPath,
              outputPath: outPath,
              targetHeight,
              crf: outputCrf,
              vertical9x16: outputAspectRatio === "9:16",
              removeInput: true,
              watermark: useVerticalCard ? null : watermarkPayload,
              verticalFrame: verticalFramePayload,
            });
          }
        };

        if (exportMode === "merged_video") {
          const finalPath = await save({
            title: "Simpan Video Kompilasi Playlist",
            defaultPath: `FutsalTag_Pro_Playlist_${Date.now()}.mp4`,
            filters: [{ name: "MP4 Video", extensions: ["mp4"] }],
          });
          if (!finalPath) {
            isExporting = false;
            exportProgress = 0;
            return;
          }

          const tempDir = await invoke<string>("get_temp_dir");
          const sep =
            tempDir.endsWith("/") || tempDir.endsWith("\\") ? "" : "/";
          const renderedClips: string[] = [];

          for (let i = 0; i < sourceSlides.length; i++) {
            assertNotCancelled();
            const slide = sourceSlides[i];
            itemProgressBase =
              15 + Math.floor((i / sourceSlides.length) * 70);
            itemProgressSpan = Math.max(
              1,
              Math.floor(70 / sourceSlides.length),
            );
            if (slide.kind === "title") {
              itemExpectedDurSec = 3.0;
              currentStepLabel = `Merender slide judul ${i + 1}/${sourceSlides.length}: ${slide.title}`;
              exportStatusMessage = `${currentStepLabel}...`;
              const pngB64 = renderTitleSlideDataUrl({
                title: slide.title,
                subtitle: slide.subtitle,
                bgColor: slide.bgColor,
                width: stillW,
                height: stillH,
              });
              const tempSlidePath = `${tempDir}${sep}futsaltag_title_${i}_${Date.now()}.mp4`;
              await invoke<string>("render_still_slide_ffmpeg", {
                imageBase64: pngB64,
                outputPath: tempSlidePath,
                durationSec: 3.0,
                targetHeight,
                vertical9x16: outputAspectRatio === "9:16",
              });
              renderedClips.push(tempSlidePath);
            } else if (slide.kind === "image") {
              itemExpectedDurSec = 3.5;
              currentStepLabel = `Merender slide gambar ${i + 1}/${sourceSlides.length}: ${slide.title}`;
              exportStatusMessage = `${currentStepLabel}...`;
              const pngB64 = await renderImageSlideDataUrl({
                imageDataUrl: slide.imageDataUrl,
                title: slide.title,
                caption: slide.caption,
                width: stillW,
                height: stillH,
              });
              const tempImgPath = `${tempDir}${sep}futsaltag_img_${i}_${Date.now()}.mp4`;
              await invoke<string>("render_still_slide_ffmpeg", {
                imageBase64: pngB64,
                outputPath: tempImgPath,
                durationSec: 3.5,
                targetHeight,
                vertical9x16: outputAspectRatio === "9:16",
              });
              renderedClips.push(tempImgPath);
            } else if (slide.kind === "clip") {
              const clip = slideToResolvedClip(slide);
              if (
                activeDeck.showTitleCardBeforeClip &&
                !slide.id.startsWith("extvid-")
              ) {
                const cardDur = activeDeck.titleCardDurationSec || 2.0;
                itemExpectedDurSec = cardDur;
                currentStepLabel = `Merender kartu judul ${i + 1}/${sourceSlides.length}: ${clip.tag.title}`;
                exportStatusMessage = `${currentStepLabel}...`;
                const cardB64 = renderClipTitleCardDataUrl({
                  matchTitle: clip.matchTitle,
                  timeLabel: `${projectStore.formatMatchClock(clip.tag.startTime)}`,
                  category: clip.tag.category,
                  categoryColor: clip.tag.color,
                  clipTitle: clip.tag.title,
                  playerLabel: clip.tag.playerLabel,
                  labels: (clip.tag.labels ?? []).map((l) => l.name),
                  width: stillW,
                  height: stillH,
                });
                const cardPath = `${tempDir}${sep}futsaltag_card_${i}_${Date.now()}.mp4`;
                await invoke<string>("render_still_slide_ffmpeg", {
                  imageBase64: cardB64,
                  outputPath: cardPath,
                  durationSec: cardDur,
                  targetHeight,
                  vertical9x16: outputAspectRatio === "9:16",
                });
                renderedClips.push(cardPath);
              }
              assertNotCancelled();
              itemExpectedDurSec = Math.max(
                0.5,
                estimateClipRenderedDuration(clip.tag, clip.useTelestration),
              );
              currentStepLabel = `Merender klip ${i + 1}/${sourceSlides.length}: [${clip.matchTitle}] ${clip.tag.title}`;
              exportStatusMessage = `${currentStepLabel}...`;
              const tempClipPath = `${tempDir}${sep}futsaltag_pl_${i}_${Date.now()}.mp4`;
              await renderClipToPath(clip, tempClipPath);
              renderedClips.push(tempClipPath);
            }
            exportProgress =
              15 + Math.floor(((i + 1) / sourceSlides.length) * 70);
          }

          assertNotCancelled();
          itemProgressBase = 85;
          itemProgressSpan = 14;
          itemExpectedDurSec = Math.max(2, totalEstimatedDurationSec);
          currentStepLabel = "Menggabungkan seluruh klip menjadi 1 video presentasi";
          exportStatusMessage = `${currentStepLabel}...`;
          await invoke<string>("concat_playlist_ffmpeg", {
            clipPaths: renderedClips,
            outputPath: finalPath,
            cleanupInputs: true,
          });

          exportProgress = 100;
          exportStatusMessage = `Selesai! Kompilasi video tersimpan di: ${finalPath}`;
          exportSuccessPath = finalPath;
          projectStore.notifyMp4ExportCompleted();
        } else {
          const targetDir = await open({
            title:
              exportMode === "grouped_folders"
                ? "Pilih Folder Utama (Subfolder Kategori Otomatis)"
                : "Pilih Folder Tujuan Klip Terpisah",
            directory: true,
            multiple: false,
          });
          if (!targetDir || typeof targetDir !== "string") {
            isExporting = false;
            exportProgress = 0;
            return;
          }

          const sep =
            targetDir.endsWith("/") || targetDir.endsWith("\\") ? "" : "/";
          for (let i = 0; i < clips.length; i++) {
            assertNotCancelled();
            const clip = clips[i];
            itemProgressBase = 10 + Math.floor((i / clips.length) * 90);
            itemProgressSpan = Math.max(1, Math.floor(90 / clips.length));
            itemExpectedDurSec = Math.max(
              0.5,
              estimateClipRenderedDuration(clip.tag, clip.useTelestration),
            );
            const safeCat = clip.tag.category.replace(/[^a-zA-Z0-9_-]/g, "_");
            const safeTitle = clip.tag.title
              .replace(/[^a-zA-Z0-9_-]/g, "_")
              .slice(0, 42);
            const safeMatch = clip.matchTitle
              .replace(/[^a-zA-Z0-9_-]/g, "_")
              .slice(0, 22);
            const matchPrefix = hasMultiMatch ? `${safeMatch}_` : "";
            const idxStr = String(i + 1).padStart(2, "0");
            let outPath: string;
            if (exportMode === "grouped_folders") {
              const subDir = `${targetDir}${sep}${safeCat}`;
              await invoke("ensure_dir", { path: subDir });
              outPath = `${subDir}${sep}${idxStr}_${matchPrefix}${safeTitle}.mp4`;
            } else {
              outPath = `${targetDir}${sep}${idxStr}_${matchPrefix}${safeCat}_${safeTitle}.mp4`;
            }

            currentStepLabel = `Merender klip ${i + 1}/${clips.length}: [${clip.matchTitle}] ${clip.tag.title}`;
            exportStatusMessage = `${currentStepLabel}...`;
            await renderClipToPath(clip, outPath);
            exportProgress = 10 + Math.floor(((i + 1) / clips.length) * 90);
          }

          exportProgress = 100;
          exportStatusMessage = `Selesai! ${clips.length} klip tersimpan di folder: ${targetDir}`;
          exportSuccessPath = targetDir;
          projectStore.notifyMp4ExportCompleted();
        }
      } else {
        for (let p = 20; p <= 100; p += 20) {
          await new Promise((r) => setTimeout(r, 250));
          exportProgress = p;
          if (p === 40)
            exportStatusMessage = "Simulasi Web: menyiapkan preview...";
          if (p === 80)
            exportStatusMessage =
              "Gunakan aplikasi desktop Tauri untuk render MP4 FFmpeg asli.";
        }
        exportStatusMessage =
          "Mode Web Demo selesai (render MP4 nyata hanya aktif di Tauri Desktop).";
        exportSuccessPath = `Web_Preview_${exportMode}`;
      }
    } catch (err: any) {
      const msg = String(err?.message || err);
      if (isExportCancelled || msg.toLowerCase().includes("dibatalkan")) {
        exportProgress = 0;
        exportStatusMessage = "Ekspor dibatalkan oleh pengguna.";
      } else {
        exportStatusMessage = `Gagal ekspor: ${msg}`;
      }
    } finally {
      if (unlistenProgress) {
        unlistenProgress();
      }
      isExporting = false;
      isExportCancelled = false;
    }
  }

  function exportCSVStats() {
    const rows = [
      [
        "Pertandingan",
        "ID",
        "Kategori Aksi",
        "Mulai (s)",
        "Selesai (s)",
        "Pemain",
        "Label",
        "Telestrasi",
        "Hasil",
        "Rating",
      ],
      ...filteredClips.map((c) => [
        `"${c.matchTitle.replace(/"/g, '""')}"`,
        c.tag.id,
        `"${c.tag.category}"`,
        c.tag.startTime.toFixed(2),
        c.tag.endTime.toFixed(2),
        `"${c.tag.playerLabel || "-"}"`,
        `"${(c.tag.labels ?? []).map((l) => l.name).join("; ") || "-"}"`,
        c.useTelestration ? "Telestrasi" : "Polos",
        `"${c.tag.outcomeLabel || "-"}"`,
        `"${c.tag.rating || "-"}"`,
      ]),
    ];

    const csvContent =
      "data:text/csv;charset=utf-8," + rows.map((e) => e.join(",")).join("\n");
    const encodedUri = encodeURI(csvContent);
    const link = document.createElement("a");
    link.setAttribute("href", encodedUri);
    link.setAttribute("download", `FutsalTag_Pro_Statistik_${Date.now()}.csv`);
    document.body.appendChild(link);
    link.click();
    document.body.removeChild(link);
  }

  async function handleExportMatchPdf() {
    if (projectStore.tags.length === 0) {
      exportStatusMessage =
        "Belum ada klip momen untuk dicetak ke Laporan PDF.";
      return;
    }
    try {
      const { exportExecutiveMatchPdfReport } = await import(
        "$lib/export/matchPdfReport"
      );
      const saved = await exportExecutiveMatchPdfReport({
        matchTitle: projectStore.videoTitle,
        durationSec: projectStore.duration,
        tags: projectStore.tags,
        roster: projectStore.roster,
        formatMatchClock: (s) => projectStore.formatMatchClock(s),
        getPlayerDisplayLabel: (p) => projectStore.getPlayerDisplayLabel(p),
      });
      if (saved) {
        exportSuccessPath = saved;
        exportStatusMessage = `Laporan Pertandingan PDF 1-Klik disimpan ke: ${saved}`;
      }
    } catch (err: any) {
      exportStatusMessage = `Gagal ekspor PDF: ${err?.message || err}`;
    }
  }

  async function handleExportSportsCodeXml() {
    if (projectStore.tags.length === 0) {
      exportStatusMessage = "Belum ada klip untuk diekspor ke XML.";
      return;
    }
    const xml = exportSportsCodeXml(projectStore.tags, projectStore.videoTitle);
    const safeName = (projectStore.videoTitle || "futsaltag")
      .replace(/[^a-zA-Z0-9_-]/g, "_")
      .toLowerCase();
    const saved = await saveTextFilePortable(
      `${safeName}_sportscode.xml`,
      xml,
      "application/xml;charset=utf-8",
      "SportsCode / Once Sport XML",
      ["xml"],
    );
    if (saved) {
      exportSuccessPath = saved;
      exportStatusMessage = `XML SportsCode/Once Sport (${projectStore.tags.length} klip) diekspor ke: ${saved}`;
    }
  }

  function applyImportedXml(xmlStr: string, sourceName: string) {
    const imported = importSportsCodeXml(xmlStr);
    if (imported.length === 0) {
      exportStatusMessage = `Tidak ditemukan klip valid di dalam "${sourceName}".`;
      return;
    }
    for (const tag of imported) {
      projectStore.addTag(tag);
    }
    exportSuccessPath = sourceName;
    exportStatusMessage = `Berhasil mengimpor ${imported.length} klip dari "${sourceName}" ke Linimasa!`;
  }

  async function handleImportSportsCodeXmlClick() {
    if (isTauriDesktop()) {
      try {
        const res = await openTextFilePortable(
          "Impor XML SportsCode / Once Sport (.xml)",
          "XML Files",
          ["xml"],
        );
        if (res) applyImportedXml(res.content, res.name);
      } catch (err: any) {
        exportStatusMessage = `Gagal impor XML: ${err?.message || err}`;
      }
    } else {
      xmlImportInputEl?.click();
    }
  }

  function handleXmlFileChange(e: Event) {
    const input = e.target as HTMLInputElement;
    if (!input.files || input.files.length === 0) return;
    const file = input.files[0];
    const reader = new FileReader();
    reader.onload = (ev) => {
      const text = ev.target?.result as string;
      if (text) {
        try {
          applyImportedXml(text, file.name);
        } catch (err: any) {
          exportStatusMessage = `Gagal impor XML: ${err?.message || err}`;
        }
      }
    };
    reader.readAsText(file);
    input.value = "";
  }

  async function handleExportExcelWorkbook() {
    const safeName = (projectStore.videoTitle || "laporan_futsal")
      .replace(/[^a-zA-Z0-9_-]/g, "_")
      .toLowerCase();
    const saved = await exportNativeXlsxPortable(
      {
        matchTitle: projectStore.videoTitle,
        tags: projectStore.tags,
        roster: projectStore.roster,
        duration: projectStore.duration,
        periodKickoffs: projectStore.periodKickoffs,
        startingLineupIds: projectStore.startingLineupIds,
        substitutions: projectStore.substitutions,
        formatMatchClock: (s) => projectStore.formatMatchClock(s),
        getPlayerDisplayLabel: (p) => projectStore.getPlayerDisplayLabel(p),
        normalizePlayerLabel: (lbl) => projectStore.normalizePlayerLabel(lbl),
        isGoalkeeper: (p) => projectStore.isGoalkeeper(p),
      },
      `${safeName}_5sheet.xlsx`,
    );
    if (saved) {
      exportSuccessPath = saved;
      exportStatusMessage = `Laporan Excel Asli (.xlsx, 5 lembar kerja) tersimpan: ${saved}`;
    }
  }
</script>

{#snippet hubTopBar()}
  <div class="header-left">
    <span class="hub-main-title">Presentasi &amp; Ekspor Video</span>
  </div>

  <div class="header-right">
    <div class="hd-more-anchor">
      <button
        type="button"
        class="btn-csv"
        onclick={(e) => {
          e.stopPropagation();
          showMoreExportMenu = !showMoreExportMenu;
        }}
      >
        <FileSpreadsheet size={14} />
        <span>Ekspor Lain</span>
        <ChevronDown size={12} />
      </button>
      {#if showMoreExportMenu}
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <div
          class="hd-dropdown"
          role="menu"
          tabindex="-1"
          onclick={(e) => e.stopPropagation()}
        >
          <button
            type="button"
            class="hd-dd-item"
            onclick={() => {
              showMoreExportMenu = false;
              exportCSVStats();
            }}
          >
            <FileSpreadsheet size={13} />
            <span>Ekspor Rekap CSV</span>
          </button>
          <button
            type="button"
            class="hd-dd-item"
            onclick={() => {
              showMoreExportMenu = false;
              handleExportMatchPdf();
            }}
          >
            <Download size={13} />
            <span>Laporan PDF (A4)</span>
          </button>
        </div>
      {/if}
    </div>
  </div>
{/snippet}

<svelte:window
  onclick={() => {
    showMoreExportMenu = false;
    openSortMenu = null;
  }}
/>
<div class="playlist-export-hub">
  <!-- MAIN BODY: MOMEN 3-COLUMN LAYOUT (CLIPS SOURCE | PREVIEW STAGE | PRESENTASI & EXPORT) -->
  <div class="hub-grid">
    <!-- COL 1: FILTER + CLIPS LIST -->
    <div class="clips-source-column">
      <ClipFilterBar compact={true} />

      <div class="playlist-items-card">
        <div class="items-header">
          <div class="title-wrap">
            <Layers size={15} />
            <span class="title-text">Klip ({sortedFilteredClips.length})</span>
          </div>
          <div class="items-hdr-actions">
            {#if sortedFilteredClips.length > 0}
              <div class="sort-dd-anchor">
                <button
                  type="button"
                  class="sort-dd-btn"
                  class:active={clipSortMode !== "default" ||
                    openSortMenu === "clips"}
                  onclick={(e) => {
                    e.stopPropagation();
                    openSortMenu = openSortMenu === "clips" ? null : "clips";
                  }}
                  title="Urutkan daftar klip"
                  aria-label="Urutkan klip"
                >
                  <ArrowUpDown size={11} />
                  <ChevronDown size={10} />
                </button>
                {#if openSortMenu === "clips"}
                  <!-- svelte-ignore a11y_click_events_have_key_events -->
                  <div
                    class="sort-dd-menu left-align"
                    role="menu"
                    tabindex="-1"
                    onclick={(e) => e.stopPropagation()}
                  >
                    <button
                      type="button"
                      class="sort-dd-item"
                      class:active={clipSortMode === "default"}
                      onclick={() => {
                        clipSortMode = "default";
                        openSortMenu = null;
                      }}
                    >
                      <span>Urutan Asli</span>
                    </button>
                    {#each CLIP_SORT_OPTIONS as opt (opt.id)}
                      <button
                        type="button"
                        class="sort-dd-item"
                        class:active={clipSortMode === opt.id}
                        onclick={() => {
                          clipSortMode = opt.id;
                          openSortMenu = null;
                        }}
                      >
                        <span>{opt.label}</span>
                      </button>
                    {/each}
                  </div>
                {/if}
              </div>
              <button
                type="button"
                class="btn-select-all"
                onclick={toggleSelectAllFiltered}
              >
                {allFilteredChecked ? "✓ Semua" : "Pilih Semua"}
              </button>
              <button
                type="button"
                class="btn-to-deck"
                onclick={sendSelectedClipsToDeck}
                title="Kirim klip tercentang (atau semua hasil saring) ke keranjang Presentasi aktif"
              >
                <ArrowRight size={12} />
                <span
                  >Ke Presentasi ({selectedClipKeys.length ||
                    sortedFilteredClips.length})</span
                >
              </button>
            {/if}
          </div>
        </div>

        <div class="items-scroll">
          {#if sortedFilteredClips.length === 0}
            <div class="empty-playlist">
              <p>Belum ada klip sesuai filter.</p>
              <span
                >Ubah filter Tag/Label/Pemain di atas, atau Scan folder pustaka
                `.futsal`.</span
              >
            </div>
          {:else}
            {#each sortedFilteredClips as clip, idx (clip.key)}
              <div
                class="playlist-item-row"
                class:active-row={previewSource === "clips" &&
                  selectedItemIndex === idx}
                onclick={() => playPresentationItem(idx)}
                role="button"
                tabindex="0"
                onkeydown={(e) => {
                  if (e.key === "Enter" || e.key === " ")
                    playPresentationItem(idx);
                }}
              >
                <div class="pir-top">
                  <input
                    type="checkbox"
                    class="clip-check-box"
                    checked={selectedClipKeys.includes(clip.key)}
                    onclick={(e) => {
                      e.stopPropagation();
                      toggleClipSelection(clip.key);
                    }}
                    aria-label="Pilih klip {clip.tag.title}"
                  />
                  <div class="item-order-box">{idx + 1}</div>
                  <span
                    class="item-cat"
                    style="background-color: {clip.tag.color}"
                  >
                    {clip.tag.category}
                  </span>
                  <span class="item-title" title={clip.tag.title}
                    >{clip.tag.title}</span
                  >
                  <span class="meta-time">
                    {fmtClipClock(clip.tag.startTime)}–{fmtClipClock(
                      clip.tag.endTime,
                    )}
                  </span>
                </div>

                <div class="pir-bottom">
                  <div class="pir-meta">
                    {#if hasMultiMatch}
                      <span class="match-pill-tag">{clip.matchTitle}</span>
                    {/if}
                    {#if clip.tag.playerLabel}
                      <span class="meta-badge">{clip.tag.playerLabel}</span>
                    {/if}
                    {#each (clip.tag.labels ?? []).slice(0, 2) as lbl}
                      <span class="meta-lbl-pill">{lbl.name}</span>
                    {/each}
                    <span class="meta-freeze">
                      {#if (clip.tag.freezeStops?.length ?? 0) > 1}
                        {clip.tag.freezeStops?.length} Jeda
                      {:else}
                        {(
                          clip.tag.freezeStops?.[0]?.duration ??
                          clip.tag.pauseDuration ??
                          3.0
                        ).toFixed(1)}s
                      {/if}
                      {clip.tag.appendCleanReplay ? "+R" : ""}
                    </span>
                  </div>

                  <!-- TELESTRATION PER-CLIP TOGGLE & REORDER -->
                  <div class="item-actions">
                    <button
                      type="button"
                      class="btn-tel-toggle"
                      class:active={clip.useTelestration}
                      onclick={(e) => {
                        e.stopPropagation();
                        projectStore.setClipTelestration(
                          clip.key,
                          !clip.useTelestration,
                        );
                      }}
                      title={clip.useTelestration
                        ? "Tampil Dengan Telestrasi (klik untuk Video Polos)"
                        : "Tampil Video Polos (klik untuk Telestrasi)"}
                    >
                      <Sparkles size={11} />
                    </button>
                    <button
                      class="btn-order"
                      disabled={idx === 0}
                      onclick={(e) => {
                        e.stopPropagation();
                        moveItem(idx, "up");
                      }}
                      title="Pindahkan ke atas"
                    >
                      <MoveUp size={12} />
                    </button>
                    <button
                      class="btn-order"
                      disabled={idx === sortedFilteredClips.length - 1}
                      onclick={(e) => {
                        e.stopPropagation();
                        moveItem(idx, "down");
                      }}
                      title="Pindahkan ke bawah"
                    >
                      <MoveDown size={12} />
                    </button>
                    <button
                      class="btn-del"
                      onclick={(e) => {
                        e.stopPropagation();
                        removeItem(idx);
                      }}
                      title="Keluarkan sementara dari ekspor"
                    >
                      <Trash2 size={12} />
                    </button>
                  </div>
                </div>
              </div>
            {/each}
          {/if}
        </div>
      </div>
    </div>

    <!-- COL 2: CENTER PREVIEW STAGE -->
    <div class="preview-column">
      <div class="presentation-player-card">
        <div class="card-bar">
          <div class="bar-title">
            <Tv size={15} />
            <span>Preview</span>
          </div>
          {#if activePreviewTitleCard}
            <span class="now-playing-badge">
              Kartu Judul · [{activePreviewTitleCard.matchTitle}] {activePreviewTitleCard.clipTitle}
            </span>
          {:else if activePreviewNonClipSlide}
            <span class="now-playing-badge">
              Slide #{selectedDeckSlideIdx + 1}: {activePreviewNonClipSlide.title}
            </span>
          {:else if activePreviewClip}
            <span class="now-playing-badge">
              [{activePreviewClip.matchTitle}] {previewSource === "deck"
                ? `Slide #${selectedDeckSlideIdx + 1}`
                : `Klip #${selectedItemIndex + 1}`}: {activePreviewClip.tag
                .title}
            </span>
          {/if}
        </div>

        <div class="video-frame" bind:this={presentationFrameEl}>
          {#if activePreviewNonClipSlide?.kind === "title"}
            <div
              class="pres-nonclip-stage"
              style="background: radial-gradient(circle at top right, rgba(56,189,248,0.18), transparent 55%), linear-gradient(135deg, {activePreviewNonClipSlide.bgColor || '#0f172a'}, #020617);"
            >
              {#if projectStore.clubLogoDataUrl && projectStore.watermarkConfig.enabled}
                <img
                  src={projectStore.clubLogoDataUrl}
                  alt="Logo Klub"
                  class="pres-title-logo"
                />
              {/if}
              <h3>{activePreviewNonClipSlide.title}</h3>
              {#if activePreviewNonClipSlide.subtitle}
                <p>{activePreviewNonClipSlide.subtitle}</p>
              {/if}
            </div>
          {:else if activePreviewNonClipSlide?.kind === "image"}
            <div class="pres-image-stage">
              <img
                src={activePreviewNonClipSlide.imageDataUrl}
                alt={activePreviewNonClipSlide.title}
              />
              {#if activePreviewNonClipSlide.title || activePreviewNonClipSlide.caption}
                <div class="pres-img-caption">
                  {[
                    activePreviewNonClipSlide.title,
                    activePreviewNonClipSlide.caption,
                  ]
                    .filter(Boolean)
                    .join(" — ")}
                </div>
              {/if}
            </div>
          {:else if activePreviewSrc}
            <!-- svelte-ignore a11y_media_has_caption -->
            <video
              bind:this={presentationVideoEl}
              src={activePreviewSrc}
              crossorigin="anonymous"
              playsinline
              preload="auto"
              class="pres-video"
              onloadedmetadata={() => {
                if (presentationVideoEl) {
                  presentationVideoEl.volume = projectStore.videoVolume;
                  presentationVideoEl.muted = projectStore.videoMuted;
                }
                syncPresentationCanvasSize();
                drawPresentationOverlay();
              }}
              onloadeddata={() => {
                syncPresentationCanvasSize();
                drawPresentationOverlay();
              }}
              onseeked={drawPresentationOverlay}
              ontimeupdate={handlePresentationTimeUpdate}
            ></video>
            <canvas bind:this={presentationTelCanvasEl} class="pres-tel-canvas"
            ></canvas>
            {#if projectStore.clubLogoDataUrl && projectStore.watermarkConfig.enabled && !activePreviewTitleCard}
              <div
                class="pres-wm-layer"
                style={previewVideoRect.width > 0
                  ? `left:${previewVideoRect.left}px;top:${previewVideoRect.top}px;width:${previewVideoRect.width}px;height:${previewVideoRect.height}px;`
                  : "inset:0;"}
              >
                <img
                  src={projectStore.clubLogoDataUrl}
                  alt="Watermark Logo Klub"
                  class="pres-live-watermark pos-{projectStore.watermarkConfig.position}"
                  style="opacity: {projectStore.watermarkConfig.opacity}; width: {Math.round(Math.max(0.04, Math.min(0.25, projectStore.watermarkConfig.scaleRatio)) * 100)}%;"
                />
              </div>
            {/if}
            {#if isPreviewFreezing && !activePreviewTitleCard}
              <div class="pres-hud-pill">
                <span
                  >JEDA ANALISIS · {Math.max(0, previewFreezeRemaining).toFixed(
                    1,
                  )}s</span
                >
              </div>
            {:else if isPreviewReplayPass && !activePreviewTitleCard}
              <div class="pres-hud-pill replay">
                <span>REPLAY BERSIH (1x)</span>
              </div>
            {/if}
          {:else}
            <div class="mock-pres-screen">
              <Film size={36} />
              <p>Pilih klip di kiri atau klik Putar</p>
              <span
                >Klik klip untuk pratinjau cepat, atau kirim ke Presentasi di
                sebelah kanan.</span
              >
            </div>
          {/if}

          {#if activePreviewTitleCard}
            <div class="pres-clip-title-card">
              <div class="pctc-top-bar">
                <span class="pctc-match"
                  >{activePreviewTitleCard.matchTitle.toUpperCase()}</span
                >
                <div class="pctc-countdown">
                  <span
                    >KARTU JUDUL · {Math.max(
                      0,
                      activePreviewTitleCard.remainingSec,
                    ).toFixed(1)}s</span
                  >
                  <button
                    type="button"
                    class="pctc-skip"
                    onclick={skipPreviewTitleCard}
                  >
                    Lewati
                  </button>
                </div>
              </div>
              <div class="pctc-pill-row">
                <span
                  class="pctc-cat"
                  style="background-color: {activePreviewTitleCard.categoryColor};"
                >
                  {activePreviewTitleCard.category.toUpperCase()}
                </span>
                <span class="pctc-clock">{activePreviewTitleCard.timeLabel}</span>
              </div>
              <div class="pctc-title">{activePreviewTitleCard.clipTitle}</div>
              {#if activePreviewTitleCard.playerLabel || activePreviewTitleCard.labels.length > 0}
                <div class="pctc-footer">
                  {[
                    activePreviewTitleCard.playerLabel,
                    ...activePreviewTitleCard.labels.slice(0, 4),
                  ]
                    .filter(Boolean)
                    .join("  •  ")}
                </div>
              {/if}
            </div>
          {/if}
        </div>

        <div class="pres-controls">
          <button
            class="btn-pres-play"
            onclick={() => {
              if (activePreviewTitleCard) {
                skipPreviewTitleCard();
              } else if (isPreviewFreezing) {
                resumePreviewFromFreeze();
              } else if (isPlayingPresentation) {
                if (presentationVideoEl) presentationVideoEl.pause();
                previewVoiceAudio?.pause();
                if (previewSlideAdvanceTimer) {
                  clearTimeout(previewSlideAdvanceTimer);
                  previewSlideAdvanceTimer = null;
                }
                isPlayingPresentation = false;
              } else if (
                previewSource === "deck" &&
                activeDeck.slides.length > 0
              ) {
                playDeckSlide(selectedDeckSlideIdx);
              } else if (sortedFilteredClips.length > 0) {
                playPresentationItem(selectedItemIndex);
              } else if (activeDeck.slides.length > 0) {
                playDeckSlide(0);
              }
            }}
          >
            {#if isPlayingPresentation}
              <Pause size={16} />
              <span>Jeda Preview</span>
            {:else}
              <Play size={16} />
              <span>Putar Preview</span>
            {/if}
          </button>

          <div class="pres-ctrl-right">
            <div class="vol-ctrl-box" title="Volume & Bisukan Audio Video">
              <button
                type="button"
                class="vol-mute-btn"
                class:muted={projectStore.videoMuted ||
                  projectStore.videoVolume === 0}
                onclick={() => projectStore.toggleVideoMute()}
                aria-label={projectStore.videoMuted
                  ? "Bunyikan Audio"
                  : "Bisukan Audio"}
              >
                {#if projectStore.videoMuted || projectStore.videoVolume === 0}
                  <VolumeX size={13} />
                {:else}
                  <Volume2 size={13} />
                {/if}
              </button>
              <input
                type="range"
                min="0"
                max="1"
                step="0.05"
                value={projectStore.videoMuted ? 0 : projectStore.videoVolume}
                style="--vol-pct: {projectStore.videoMuted ? 0 : Math.round(projectStore.videoVolume * 100)}%;"
                oninput={(e) =>
                  projectStore.setVideoVolume(
                    parseFloat((e.currentTarget as HTMLInputElement).value),
                  )}
                class="vol-range-slider"
                aria-label="Volume Preview"
              />
            </div>

            <span class="pres-counter">
              {previewSource === "deck"
                ? `${activeDeck.slides.length} Slide Presentasi`
                : `${sortedFilteredClips.length} Klip Terfilter`}
            </span>
          </div>
        </div>
      </div>
    </div>

    <!-- COL 3: MULTI-PRESENTATION DECK | EXPORT SETTINGS -->
    <div class="export-column">
      <div class="export-tab-switch" role="tablist">
        <button
          type="button"
          role="tab"
          aria-selected={rightPanelTab === "deck"}
          class="ets-btn"
          class:active={rightPanelTab === "deck"}
          onclick={() => (rightPanelTab = "deck")}
        >
          Daftar Presentasi ({activeDeck.slides.length})
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={rightPanelTab === "export"}
          class="ets-btn"
          class:active={rightPanelTab === "export"}
          onclick={() => (rightPanelTab = "export")}
        >
          Pengaturan Ekspor
        </button>
      </div>

      {#if rightPanelTab === "deck"}
        {#if isExporting || exportProgress > 0 || exportStatusMessage.includes("dibatalkan")}
          <div class="progress-wrap deck-progress-mini">
            <div class="progress-bar-bg">
              <div
                class="progress-bar-fill"
                style="width: {exportProgress}%"
              ></div>
            </div>
            <div class="progress-meta">
              <span class="status-msg">{exportStatusMessage}</span>
              <div class="progress-meta-right">
                <span class="pct-num">{exportProgress}%</span>
                {#if isExporting}
                  <button
                    type="button"
                    class="btn-cancel-export"
                    disabled={isExportCancelled}
                    onclick={handleCancelExport}
                  >
                    {isExportCancelled ? "Batal..." : "Batalkan"}
                  </button>
                {/if}
              </div>
            </div>
          </div>
        {/if}
        {#if exportSuccessPath}
          <div class="success-box">
            <CheckCircle2 size={16} />
            <span>File berhasil dirender: {exportSuccessPath}</span>
          </div>
        {/if}
        <!-- MULTI-PRESENTATION DECK BASKET (MOMEN STYLE) -->
        <div class="export-config-card deck-basket-card">
          <div class="deck-top-bar">
            <select
              class="deck-select"
              value={activeDeck.id}
              onchange={(e) => {
                deckFormMode = null;
                projectStore.selectPresentationDeck(e.currentTarget.value);
              }}
              aria-label="Pilih Deck Presentasi"
            >
              {#each projectStore.presentationDecks as deck (deck.id)}
                <option value={deck.id}
                  >{deck.title} ({deck.slides.length})</option
                >
              {/each}
            </select>
            <button
              type="button"
              class="deck-icon-btn"
              class:active={deckFormMode === "create"}
              onclick={handleCreateDeck}
              title="Buat presentasi baru"
            >
              <Plus size={13} />
            </button>
            <button
              type="button"
              class="deck-icon-btn"
              class:active={deckFormMode === "rename"}
              onclick={handleRenameDeck}
              title="Ubah nama presentasi"
            >
              <Pencil size={12} />
            </button>
            <button
              type="button"
              class="deck-icon-btn danger"
              class:active={deckFormMode === "delete"}
              disabled={projectStore.presentationDecks.length <= 1}
              onclick={handleDeleteDeck}
              title={projectStore.presentationDecks.length <= 1
                ? "Minimal harus ada 1 presentasi (klik + untuk membuat presentasi baru dulu)"
                : "Hapus presentasi ini"}
            >
              <Trash2 size={12} />
            </button>
            {#if activeDeck.slides.length > 1}
              <div class="sort-dd-anchor">
                <button
                  type="button"
                  class="deck-icon-btn"
                  class:active={openSortMenu === "deck"}
                  onclick={(e) => {
                    e.stopPropagation();
                    openSortMenu = openSortMenu === "deck" ? null : "deck";
                  }}
                  title="Urutkan klip di daftar presentasi"
                  aria-label="Urutkan presentasi"
                >
                  <ArrowUpDown size={12} />
                </button>
                {#if openSortMenu === "deck"}
                  <!-- svelte-ignore a11y_click_events_have_key_events -->
                  <div
                    class="sort-dd-menu"
                    role="menu"
                    tabindex="-1"
                    onclick={(e) => e.stopPropagation()}
                  >
                    {#each CLIP_SORT_OPTIONS as opt (opt.id)}
                      <button
                        type="button"
                        class="sort-dd-item"
                        onclick={() => {
                          projectStore.sortActiveDeckSlides(opt.id);
                          openSortMenu = null;
                        }}
                      >
                        <span>{opt.label}</span>
                      </button>
                    {/each}
                  </div>
                {/if}
              </div>
            {/if}
          </div>

          {#if deckFormMode === "create" || deckFormMode === "rename"}
            <div class="deck-inline-form">
              <input
                bind:this={deckInputEl}
                type="text"
                class="dif-input"
                bind:value={deckNameDraft}
                placeholder={deckFormMode === "create" ? "Nama presentasi baru..." : "Nama presentasi..."}
                onkeydown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    submitDeckForm();
                  } else if (e.key === "Escape") {
                    e.preventDefault();
                    deckFormMode = null;
                  }
                }}
              />
              <button
                type="button"
                class="dif-btn primary"
                disabled={!deckNameDraft.trim()}
                onclick={submitDeckForm}
              >
                {deckFormMode === "create" ? "Buat" : "Simpan"}
              </button>
              <button
                type="button"
                class="dif-btn"
                onclick={() => (deckFormMode = null)}
              >
                Batal
              </button>
            </div>
          {:else if deckFormMode === "delete"}
            <div class="deck-inline-form">
              <span class="dif-confirm-text">Hapus "{activeDeck.title}"?</span>
              <button type="button" class="dif-btn danger" onclick={confirmDeleteDeck}>
                Hapus
              </button>
              <button type="button" class="dif-btn" onclick={() => (deckFormMode = null)}>
                Batal
              </button>
            </div>
          {/if}

          <div class="deck-title-card-toggle">
            <label class="dtct-top">
              <div class="dtct-text">
                <strong
                  >Kartu judul sebelum tiap klip ({activeDeck.titleCardDurationSec ||
                    2} detik)</strong
                >
                <span
                  >Pertandingan, menit, dan tag tampil {activeDeck.titleCardDurationSec ||
                    2} detik sebelum klip diputar.</span
                >
              </div>
              <input
                type="checkbox"
                checked={activeDeck.showTitleCardBeforeClip}
                onchange={(e) =>
                  projectStore.setActiveDeckTitleCard(
                    e.currentTarget.checked,
                    activeDeck.titleCardDurationSec || 2,
                  )}
              />
            </label>
            {#if activeDeck.showTitleCardBeforeClip}
              <div class="dtct-dur-row">
                <span class="dtct-dur-lbl">Durasi kartu:</span>
                <div class="dtct-dur-pills">
                  {#each [1.5, 2, 3] as sec}
                    <button
                      type="button"
                      class="dtct-dur-pill"
                      class:active={(activeDeck.titleCardDurationSec || 2) ===
                        sec}
                      onclick={() =>
                        projectStore.setActiveDeckTitleCard(true, sec)}
                    >
                      {sec}s
                    </button>
                  {/each}
                </div>
              </div>
            {/if}
          </div>

          <div class="deck-slides-list">
            {#if activeDeck.slides.length === 0}
              <div class="deck-empty-hint">
                Keranjang presentasi masih kosong. Klik <strong
                  >Ke Presentasi</strong
                >
                di kiri, atau gunakan seluruh {sortedFilteredClips.length} klip
                terfilter saat ekspor.
              </div>
            {:else}
              {#each activeDeck.slides as slide, idx (slide.id)}
                {#if activeDeck.showTitleCardBeforeClip && slide.kind === "clip" && !slide.id.startsWith("extvid-")}
                  <button
                    type="button"
                    class="deck-auto-title-row"
                    onclick={() => playDeckSlide(idx, true)}
                    title="Klik untuk preview kartu judul + klip ini"
                  >
                    <span class="dat-badge"
                      >JUDUL · {activeDeck.titleCardDurationSec || 2}s</span
                    >
                    <span class="dat-info">
                      {slide.tag.category} · {fmtClipClock(slide.tag.startTime)} · {slide.matchTitle ||
                        projectStore.videoTitle}
                    </span>
                  </button>
                {/if}
                <div
                  class="deck-slide-row"
                  class:active-row={previewSource === "deck" &&
                    selectedDeckSlideIdx === idx}
                  onclick={() => playDeckSlide(idx)}
                  role="button"
                  tabindex="0"
                  onkeydown={(e) => {
                    if (e.key === "Enter" || e.key === " ") playDeckSlide(idx);
                  }}
                >
                  <span class="deck-kind-badge kind-{slide.kind}">
                    {slide.kind === "title"
                      ? "JUDUL"
                      : slide.kind === "image"
                        ? "GAMBAR"
                        : slide.id.startsWith("extvid-")
                          ? "VIDEO"
                          : "KLIP"}
                  </span>
                  <span class="deck-slide-title" title={slide.title}
                    >{slide.title}</span
                  >
                  {#if slide.kind === "clip" && !slide.id.startsWith("extvid-")}
                    <button
                      type="button"
                      class="btn-tel-toggle"
                      class:active={slide.showTelestration !== false}
                      onclick={(e) => {
                        e.stopPropagation();
                        projectStore.toggleActiveDeckClipTelestration(slide.id);
                      }}
                      title="Toggle Telestrasi untuk klip ini"
                    >
                      <Sparkles size={10} />
                    </button>
                  {/if}
                  <button
                    type="button"
                    class="btn-order"
                    disabled={idx === 0}
                    onclick={(e) => {
                      e.stopPropagation();
                      projectStore.moveActiveDeckSlide(idx, -1);
                    }}
                    title="Naikkan"
                  >
                    <MoveUp size={11} />
                  </button>
                  <button
                    type="button"
                    class="btn-order"
                    disabled={idx === activeDeck.slides.length - 1}
                    onclick={(e) => {
                      e.stopPropagation();
                      projectStore.moveActiveDeckSlide(idx, 1);
                    }}
                    title="Turunkan"
                  >
                    <MoveDown size={11} />
                  </button>
                  <button
                    type="button"
                    class="btn-del"
                    onclick={(e) => {
                      e.stopPropagation();
                      projectStore.removeActiveDeckSlide(slide.id);
                    }}
                    title="Hapus dari presentasi"
                  >
                    <Trash2 size={11} />
                  </button>
                </div>
              {/each}
            {/if}
          </div>

          <div class="deck-insert-bar">
            <button
              type="button"
              class="deck-ins-btn"
              onclick={() => (showTitleSlideForm = !showTitleSlideForm)}
            >
              <Type size={12} />
              <span>Judul</span>
            </button>
            <button
              type="button"
              class="deck-ins-btn"
              onclick={() => deckImageInputEl?.click()}
            >
              <ImageIcon size={12} />
              <span>Gambar</span>
            </button>
            <button
              type="button"
              class="deck-ins-btn"
              onclick={handleAddDeckVideoClick}
            >
              <Video size={12} />
              <span>Video</span>
            </button>
            <input
              bind:this={deckImageInputEl}
              type="file"
              accept="image/*"
              class="hidden"
              onchange={handleDeckImageSelected}
            />
            <input
              bind:this={deckVideoInputEl}
              type="file"
              accept="video/*"
              class="hidden"
              onchange={handleDeckVideoInputSelected}
            />
          </div>

          {#if showTitleSlideForm}
            <div class="deck-title-form">
              <input
                type="text"
                placeholder="Judul Slide (mis. Babak 1 — Pressing)"
                bind:value={newSlideTitle}
                class="dtf-input"
              />
              <input
                type="text"
                placeholder="Subjudul opsional..."
                bind:value={newSlideSubtitle}
                class="dtf-input"
              />
              <div class="dtf-actions">
                <input
                  type="color"
                  bind:value={newSlideBgColor}
                  title="Warna latar slide"
                />
                <button
                  type="button"
                  class="btn-res"
                  onclick={() => (showTitleSlideForm = false)}>Batal</button
                >
                <button
                  type="button"
                  class="btn-res active"
                  onclick={handleAddTitleSlide}>Sisipkan</button
                >
              </div>
            </div>
          {/if}

          <div class="deck-bottom-ctas">
            <button
              type="button"
              class="btn-deck-pres"
              onclick={handleOpenPresentationFromDeck}
            >
              <MonitorPlay size={14} />
              <span>Putar Layar Penuh</span>
            </button>
            <button
              type="button"
              class="btn-deck-merge"
              disabled={isExporting}
              onclick={() => {
                exportMode = "merged_video";
                triggerExport();
              }}
            >
              <Film size={14} />
              <span>Jadikan Satu Video</span>
            </button>
          </div>
        </div>
      {:else}
        <div class="export-config-card">
          <div class="config-header">
            <Settings2 size={16} />
            <span>Pengaturan Format Ekspor Video</span>
          </div>

          <!-- 3 ONCE SPORT EXPORT MODES -->
          <div class="mode-select-group">
            <label
              class="mode-option"
              class:selected={exportMode === "merged_video"}
            >
              <input
                type="radio"
                bind:group={exportMode}
                value="merged_video"
              />
              <div class="mode-text">
                <span class="mode-title"
                  >1. Gabung Menjadi 1 Video Utuh (Merge)</span
                >
                <span class="mode-desc">
                  Menggabungkan seluruh klip playlist menjadi 1 file video MP4
                  bersambung. Sangat cocok untuk rapat analisis tim.
                </span>
              </div>
            </label>

            <label
              class="mode-option"
              class:selected={exportMode === "separate_clips"}
            >
              <input
                type="radio"
                bind:group={exportMode}
                value="separate_clips"
              />
              <div class="mode-text">
                <span class="mode-title"
                  >2. Ekspor Klip Terpisah di 1 Folder</span
                >
                <span class="mode-desc">
                  Merender setiap aksi ke file mandiri: Klip_01_Gol.mp4,
                  Klip_02_Pressing.mp4, dll.
                </span>
              </div>
            </label>

            <label
              class="mode-option"
              class:selected={exportMode === "grouped_folders"}
            >
              <input
                type="radio"
                bind:group={exportMode}
                value="grouped_folders"
              />
              <div class="mode-text">
                <span class="mode-title">3. Kelompokkan ke Folder Aksi</span>
                <span class="mode-desc">
                  Otomatis membuat subfolder sesuai nama aksi: folder Gol/,
                  folder Set_Piece/, folder Transisi/.
                </span>
              </div>
            </label>
          </div>

          <!-- DRAWINGS & PAUSE CHECKBOX -->
          <div class="options-checklist">
            <label class="check-label">
              <input
                type="checkbox"
                checked={projectStore.globalIncludeTelestration}
                onchange={(e) =>
                  projectStore.setAllClipsTelestration(e.currentTarget.checked)}
              />
              <span
                >Sertakan Anotasi Telestrasi & Waktu Jeda Freeze-Frame (Global)</span
              >
            </label>

            <div class="res-row">
              <span class="res-title">Resolusi Output Video:</span>
              <div class="res-buttons">
                <button
                  class="btn-res"
                  class:active={outputResolution === "2160p"}
                  onclick={() => (outputResolution = "2160p")}
                >
                  4K (2160p)
                </button>
                <button
                  class="btn-res"
                  class:active={outputResolution === "1080p"}
                  onclick={() => (outputResolution = "1080p")}
                >
                  1080p (Full HD)
                </button>
                <button
                  class="btn-res"
                  class:active={outputResolution === "720p"}
                  onclick={() => (outputResolution = "720p")}
                >
                  720p (HD)
                </button>
              </div>
            </div>

            <div class="res-row">
              <span class="res-title">Rasio Video:</span>
              <div class="res-buttons">
                <button
                  class="btn-res"
                  class:active={outputAspectRatio === "16:9"}
                  onclick={() => (outputAspectRatio = "16:9")}
                >
                  16:9 Landscape
                </button>
                <button
                  class="btn-res"
                  class:active={outputAspectRatio === "9:16"}
                  onclick={() => (outputAspectRatio = "9:16")}
                >
                  9:16 Reels / IG
                </button>
              </div>
            </div>

            {#if outputAspectRatio === "9:16"}
              {@const vf = projectStore.verticalFrameConfig}
              <div class="vf-editor-box">
                <input
                  bind:this={verticalLogoInputEl}
                  type="file"
                  accept="image/*"
                  class="hidden"
                  onchange={handleVerticalLogoSelected}
                />
                <div class="vf-editor-hdr">
                  <span class="res-title">Bingkai 9:16 Kustom</span>
                  <div class="res-buttons">
                    <button
                      type="button"
                      class="btn-res"
                      class:active={vf.mode === "pro-card"}
                      onclick={() =>
                        projectStore.updateVerticalFrameConfig({
                          mode: "pro-card",
                        })}
                    >
                      Kartu Pro
                    </button>
                    <button
                      type="button"
                      class="btn-res"
                      class:active={vf.mode === "blur"}
                      onclick={() =>
                        projectStore.updateVerticalFrameConfig({
                          mode: "blur",
                        })}
                    >
                      Blur Polos
                    </button>
                  </div>
                </div>

                {#if vf.mode === "pro-card"}
                  <div class="vf-editor-body">
                    <canvas
                      bind:this={verticalPreviewCanvas}
                      width="540"
                      height="960"
                      class="vf-preview-canvas"
                      aria-label="Preview bingkai 9:16"
                    ></canvas>

                    <div class="vf-controls-col">
                      <div class="vf-presets">
                        {#each [...VERTICAL_FRAME_PRESETS, ...projectStore.customVerticalFramePresets] as p (p.id)}
                          <div
                            class="vf-preset-chip"
                            class:active={projectStore.activeVerticalPresetId === p.id}
                          >
                            <button
                              type="button"
                              class="vf-preset-apply"
                              onclick={() => projectStore.applyVerticalFramePreset(p)}
                              title="Terapkan preset {p.label}"
                            >
                              <span
                                class="vf-preset-dot"
                                style="background-color: {p.config.secondaryColor || '#38bdf8'};"
                              ></span>
                              <span>{p.label}</span>
                            </button>
                            {#if !p.builtIn}
                              <button
                                type="button"
                                class="vf-preset-del"
                                aria-label="Hapus preset {p.label}"
                                title="Hapus preset {p.label}"
                                onclick={(e) => {
                                  e.stopPropagation();
                                  projectStore.deleteCustomVerticalFramePreset(p.id);
                                }}
                              >
                                ×
                              </button>
                            {/if}
                          </div>
                        {/each}
                        {#if !showSaveVfPreset}
                          <button
                            type="button"
                            class="btn-res vf-preset-add"
                            onclick={() => (showSaveVfPreset = true)}
                            title="Simpan pengaturan bingkai 9:16 saat ini sebagai preset baru"
                          >
                            + Simpan Preset
                          </button>
                        {/if}
                      </div>

                      {#if showSaveVfPreset}
                        <div class="vf-save-preset-row">
                          <input
                            type="text"
                            class="vf-preset-input"
                            bind:value={newVfPresetName}
                            maxlength="32"
                            placeholder="Nama preset 9:16..."
                            onkeydown={(e) => {
                              if (e.key === "Enter") handleSaveVfPreset();
                              if (e.key === "Escape") {
                                showSaveVfPreset = false;
                                newVfPresetName = "";
                              }
                            }}
                          />
                          <button
                            type="button"
                            class="btn-res active"
                            disabled={!newVfPresetName.trim()}
                            onclick={handleSaveVfPreset}
                          >
                            Simpan
                          </button>
                          <button
                            type="button"
                            class="btn-res"
                            onclick={() => {
                              showSaveVfPreset = false;
                              newVfPresetName = "";
                            }}
                          >
                            Batal
                          </button>
                        </div>
                      {/if}

                      <label class="vf-field">
                        <span>Nama Brand / Header</span>
                        <input
                          type="text"
                          value={vf.brandName}
                          maxlength="36"
                          placeholder="ARF FUTSALTAG"
                          oninput={(e) =>
                            projectStore.updateVerticalFrameConfig({
                              brandName: (e.currentTarget as HTMLInputElement)
                                .value,
                            })}
                        />
                      </label>

                      <div class="vf-logo-row">
                        <label class="vf-check">
                          <input
                            type="checkbox"
                            checked={vf.showLogo}
                            onchange={(e) =>
                              projectStore.updateVerticalFrameConfig({
                                showLogo: (e.currentTarget as HTMLInputElement)
                                  .checked,
                              })}
                          />
                          <span>Logo</span>
                        </label>
                        <button
                          type="button"
                          class="btn-res"
                          onclick={() => verticalLogoInputEl?.click()}
                        >
                          {vf.customLogoDataUrl ? "Ganti Logo" : "Upload Logo"}
                        </button>
                        {#if vf.customLogoDataUrl}
                          <button
                            type="button"
                            class="btn-res"
                            onclick={() =>
                              projectStore.updateVerticalFrameConfig({
                                customLogoDataUrl: null,
                              })}
                          >
                            Reset
                          </button>
                        {/if}
                      </div>

                      <div class="vf-two-col">
                        <label class="vf-field">
                          <span>ID Instagram</span>
                          <input
                            type="text"
                            value={vf.instagramHandle}
                            maxlength="40"
                            placeholder="@akun.ig"
                            oninput={(e) =>
                              projectStore.updateVerticalFrameConfig({
                                instagramHandle: (
                                  e.currentTarget as HTMLInputElement
                                ).value,
                              })}
                          />
                        </label>
                        <label class="vf-field">
                          <span>ID TikTok</span>
                          <input
                            type="text"
                            value={vf.tiktokHandle}
                            maxlength="40"
                            placeholder="@akun.tiktok"
                            oninput={(e) =>
                              projectStore.updateVerticalFrameConfig({
                                tiktokHandle: (
                                  e.currentTarget as HTMLInputElement
                                ).value,
                              })}
                          />
                        </label>
                      </div>

                      <div class="vf-logo-row">
                        <span class="vf-mini-lbl">Judul:</span>
                        <button
                          type="button"
                          class="btn-res"
                          class:active={vf.titleMode === "auto"}
                          onclick={() =>
                            projectStore.updateVerticalFrameConfig({
                              titleMode: "auto",
                            })}
                        >
                          Otomatis Klip
                        </button>
                        <button
                          type="button"
                          class="btn-res"
                          class:active={vf.titleMode === "manual"}
                          onclick={() =>
                            projectStore.updateVerticalFrameConfig({
                              titleMode: "manual",
                            })}
                        >
                          Tetap
                        </button>
                      </div>

                      {#if vf.titleMode === "manual"}
                        <label class="vf-field">
                          <span>Teks Judul Tetap</span>
                          <input
                            type="text"
                            value={vf.manualTitle}
                            maxlength="80"
                            oninput={(e) =>
                              projectStore.updateVerticalFrameConfig({
                                manualTitle: (
                                  e.currentTarget as HTMLInputElement
                                ).value,
                              })}
                          />
                        </label>
                      {/if}

                      <label class="vf-field">
                        <span>Subjudul Opsional</span>
                        <input
                          type="text"
                          value={vf.subtitleText}
                          maxlength="60"
                          placeholder="Mis. Babak 1 · PFL"
                          oninput={(e) =>
                            projectStore.updateVerticalFrameConfig({
                              subtitleText: (
                                e.currentTarget as HTMLInputElement
                              ).value,
                            })}
                        />
                      </label>

                      <div class="vf-logo-row">
                        <span class="vf-mini-lbl">Video:</span>
                        <button
                          type="button"
                          class="btn-res"
                          class:active={vf.videoFit === "zoom"}
                          onclick={() =>
                            projectStore.updateVerticalFrameConfig({
                              videoFit: "zoom",
                            })}
                        >
                          Zoom 4:5
                        </button>
                        <button
                          type="button"
                          class="btn-res"
                          class:active={vf.videoFit === "contain"}
                          onclick={() =>
                            projectStore.updateVerticalFrameConfig({
                              videoFit: "contain",
                            })}
                        >
                          Utuh 16:9
                        </button>
                      </div>

                      {#if vf.videoFit === "zoom"}
                        <div class="vf-logo-row">
                          <span class="vf-mini-lbl">Fokus:</span>
                          {#each [
                            { id: "auto-ai", label: "Auto AI" },
                            { id: "left", label: "Kiri" },
                            { id: "center", label: "Tengah" },
                            { id: "right", label: "Kanan" },
                          ] as opt (opt.id)}
                            <button
                              type="button"
                              class="btn-res"
                              class:active={vf.cropFocus === opt.id}
                              onclick={() =>
                                projectStore.updateVerticalFrameConfig({
                                  cropFocus: opt.id as
                                    | "auto-ai"
                                    | "left"
                                    | "center"
                                    | "right",
                                })}
                            >
                              {opt.label}
                            </button>
                          {/each}
                        </div>
                      {/if}

                      <div class="vf-checks-row">
                        <label class="vf-check">
                          <input
                            type="checkbox"
                            checked={vf.showFooter}
                            onchange={(e) =>
                              projectStore.updateVerticalFrameConfig({
                                showFooter: (
                                  e.currentTarget as HTMLInputElement
                                ).checked,
                              })}
                          />
                          <span>Footer</span>
                        </label>
                        <label class="vf-check">
                          <input
                            type="checkbox"
                            checked={vf.showCorners}
                            onchange={(e) =>
                              projectStore.updateVerticalFrameConfig({
                                showCorners: (
                                  e.currentTarget as HTMLInputElement
                                ).checked,
                              })}
                          />
                          <span>Diagonal</span>
                        </label>
                        <label class="vf-check">
                          <input
                            type="checkbox"
                            checked={vf.showCourtLines}
                            onchange={(e) =>
                              projectStore.updateVerticalFrameConfig({
                                showCourtLines: (
                                  e.currentTarget as HTMLInputElement
                                ).checked,
                              })}
                          />
                          <span>Lapangan</span>
                        </label>
                      </div>

                      <div class="vf-colors-row">
                        <label class="vf-color-chip">
                          <input
                            type="color"
                            value={vf.bgColor}
                            oninput={(e) =>
                              projectStore.updateVerticalFrameConfig({
                                bgColor: (e.currentTarget as HTMLInputElement)
                                  .value,
                              })}
                          />
                          <span>Latar</span>
                        </label>
                        <label class="vf-color-chip">
                          <input
                            type="color"
                            value={vf.accentColor}
                            oninput={(e) =>
                              projectStore.updateVerticalFrameConfig({
                                accentColor: (
                                  e.currentTarget as HTMLInputElement
                                ).value,
                              })}
                          />
                          <span>Teks</span>
                        </label>
                        <label class="vf-color-chip">
                          <input
                            type="color"
                            value={vf.secondaryColor}
                            oninput={(e) =>
                              projectStore.updateVerticalFrameConfig({
                                secondaryColor: (
                                  e.currentTarget as HTMLInputElement
                                ).value,
                              })}
                          />
                          <span>Aksen</span>
                        </label>
                        <label class="vf-color-chip">
                          <input
                            type="color"
                            value={vf.footerBgColor}
                            oninput={(e) =>
                              projectStore.updateVerticalFrameConfig({
                                footerBgColor: (
                                  e.currentTarget as HTMLInputElement
                                ).value,
                              })}
                          />
                          <span>Footer</span>
                        </label>
                      </div>
                    </div>
                  </div>
                {/if}
              </div>
            {/if}

            <div class="res-row">
              <span class="res-title">Kualitas (CRF):</span>
              <div class="res-buttons">
                <button
                  class="btn-res"
                  class:active={outputCrf === 18}
                  onclick={() => (outputCrf = 18)}
                >
                  Tinggi (18)
                </button>
                <button
                  class="btn-res"
                  class:active={outputCrf === 23}
                  onclick={() => (outputCrf = 23)}
                >
                  Standar (23)
                </button>
                <button
                  class="btn-res"
                  class:active={outputCrf === 28}
                  onclick={() => (outputCrf = 28)}
                >
                  Ringan WA (28)
                </button>
              </div>
            </div>

            {#if sortedFilteredClips.length > 0}
              <div class="res-row">
                <span class="res-title"
                  >Estimasi Ukuran ({totalEstimatedDurationSec.toFixed(0)} dtk):</span
                >
                <span class="btn-res active">{estimatedTotalSizeText}</span>
              </div>
            {/if}

            <div class="wm-export-box">
              <input
                bind:this={wmLogoInputEl}
                type="file"
                accept="image/*"
                class="hidden"
                onchange={handleWmLogoSelected}
              />
              <div class="wm-box-hdr">
                <span class="res-title">Watermark Logo Klub di Video:</span>
                <div class="wm-box-actions">
                  <button
                    type="button"
                    class="btn-res"
                    onclick={() => wmLogoInputEl?.click()}
                  >
                    {projectStore.clubLogoDataUrl
                      ? "Ganti Logo"
                      : "+ Upload Logo"}
                  </button>
                  {#if projectStore.clubLogoDataUrl}
                    <button
                      type="button"
                      class="btn-res"
                      class:active={projectStore.watermarkConfig.enabled}
                      onclick={() => {
                        projectStore.watermarkConfig.enabled =
                          !projectStore.watermarkConfig.enabled;
                        projectStore.markDirty();
                      }}
                    >
                      {projectStore.watermarkConfig.enabled
                        ? "Aktif"
                        : "Nonaktif"}
                    </button>
                  {/if}
                </div>
              </div>
              {#if projectStore.clubLogoDataUrl && projectStore.watermarkConfig.enabled}
                <div class="res-buttons">
                  {#each [{ id: "top-right", lbl: "Atas Kanan" }, { id: "top-left", lbl: "Atas Kiri" }, { id: "bottom-right", lbl: "Bawah Kanan" }, { id: "bottom-left", lbl: "Bawah Kiri" }] as pos}
                    <button
                      type="button"
                      class="btn-res"
                      class:active={projectStore.watermarkConfig.position ===
                        pos.id}
                      onclick={() => {
                        projectStore.watermarkConfig.position = pos.id as any;
                        projectStore.markDirty();
                      }}
                    >
                      {pos.lbl}
                    </button>
                  {/each}
                </div>
                <div class="res-row">
                  <span class="res-title"
                    >Opasitas ({Math.round(
                      projectStore.watermarkConfig.opacity * 100,
                    )}%):</span
                  >
                  <input
                    type="range"
                    min="0.2"
                    max="1"
                    step="0.05"
                    bind:value={projectStore.watermarkConfig.opacity}
                    onchange={() => projectStore.markDirty()}
                  />
                </div>
              {/if}
            </div>
          </div>

          <!-- PROGRESS & STATUS -->
          {#if isExporting || exportProgress > 0 || exportStatusMessage.includes("dibatalkan")}
            <div class="progress-wrap">
              <div class="progress-bar-bg">
                <div
                  class="progress-bar-fill"
                  style="width: {exportProgress}%"
                ></div>
              </div>
              <div class="progress-meta">
                <span class="status-msg">{exportStatusMessage}</span>
                <div class="progress-meta-right">
                  <span class="pct-num">{exportProgress}%</span>
                  {#if isExporting}
                    <button
                      type="button"
                      class="btn-cancel-export"
                      disabled={isExportCancelled}
                      onclick={handleCancelExport}
                    >
                      {isExportCancelled ? "Batal..." : "Batalkan"}
                    </button>
                  {/if}
                </div>
              </div>
            </div>
          {/if}

          {#if exportSuccessPath}
            <div class="success-box">
              <CheckCircle2 size={16} />
              <span>File berhasil dirender: {exportSuccessPath}</span>
            </div>
          {/if}

          <button
            class="btn-render-action"
            onclick={triggerExport}
            disabled={isExporting}
          >
            <Film size={16} />
            <span
              >{isExporting
                ? "Sedang Memproses Render..."
                : "Render & Simpan Video"}</span
            >
          </button>
        </div>

        <!-- INTEROPERABILITY & MULTI-SHEET REPORTS CARD -->
        <div class="export-config-card interop-card">
          <div class="config-header">
            <FileCode2 size={16} />
            <span>Interoperabilitas & Laporan Industri</span>
          </div>
          <div class="interop-grid">
            <button
              type="button"
              class="btn-interop"
              onclick={handleImportSportsCodeXmlClick}
            >
              <Upload size={13} />
              <span>Impor XML (Once/SportsCode)</span>
            </button>
            <input
              bind:this={xmlImportInputEl}
              type="file"
              accept=".xml"
              onchange={handleXmlFileChange}
              style="display: none;"
            />
            <button
              type="button"
              class="btn-interop"
              onclick={handleExportSportsCodeXml}
            >
              <Download size={13} />
              <span>Ekspor XML SportsCode</span>
            </button>
            <button
              type="button"
              class="btn-interop btn-interop-excel"
              onclick={handleExportExcelWorkbook}
            >
              <FileSpreadsheet size={13} />
              <span>Ekspor Excel (.xlsx)</span>
            </button>
            <button
              type="button"
              class="btn-interop btn-interop-pdf"
              onclick={handleExportMatchPdf}
            >
              <Download size={13} />
              <span>Laporan PDF 1-Klik (A4)</span>
            </button>
            <button
              type="button"
              class="btn-interop"
              onclick={handleExportHtmlStats}
              title="Ekspor file .html interaktif mandiri untuk dibuka langsung di HP / WhatsApp pemain"
            >
              <Globe size={13} />
              <span>Statistik HTML (Mobile)</span>
            </button>
          </div>
        </div>
      {/if}
    </div>
  </div>
</div>

<style>
  .playlist-export-hub {
    width: 100%;
    height: 100%;
    display: flex;
    flex-direction: column;
    background: radial-gradient(circle at 50% 0%, #0c1c38 0%, #060b14 100%);
    color: #f0f6fc;
    overflow: hidden;
  }

  .header-left {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    flex: 1;
    overflow: hidden;
  }

  .hub-main-title {
    font-size: 12px;
    font-weight: 700;
    color: #f0f6fc;
    letter-spacing: 0.02em;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .header-right {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
    white-space: nowrap;
  }

  .btn-csv {
    display: flex;
    align-items: center;
    gap: 5px;
    background-color: #0d233a;
    border: 1px solid #1e4570;
    color: #38bdf8;
    padding: 4px 10px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 600;
    white-space: nowrap;
    flex-shrink: 0;
    cursor: pointer;
    transition: all 0.15s ease;
  }

  .btn-csv:hover {
    background-color: #123456;
    border-color: #38bdf8;
    box-shadow: 0 0 10px rgba(56, 189, 248, 0.2);
  }

  .btn-primary-export {
    display: flex;
    align-items: center;
    gap: 6px;
    background: linear-gradient(135deg, #0284c7, #2563eb);
    color: #ffffff;
    border: 1px solid #38bdf8;
    padding: 6px 16px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 700;
    cursor: pointer;
    box-shadow: 0 4px 14px rgba(2, 132, 199, 0.35);
    transition: all 0.2s ease;
  }

  .btn-primary-export:hover:not(:disabled) {
    background: linear-gradient(135deg, #0369a1, #1d4ed8);
    box-shadow: 0 6px 20px rgba(2, 132, 199, 0.5);
  }

  .btn-primary-export:disabled {
    opacity: 0.6;
    cursor: not-allowed;
  }

  /* GRID (MOMEN 3-COLUMN: FILTER+KLIP | PREVIEW | PRESENTASI/EKSPOR) */
  .hub-grid {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: minmax(275px, 325px) minmax(0, 1fr) minmax(
        325px,
        390px
      );
    gap: 12px;
    padding: 12px 14px;
    overflow: hidden;
    box-sizing: border-box;
  }

  .clips-source-column,
  .preview-column {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
  }

  .preview-column .presentation-player-card {
    flex: 1;
    min-height: 0;
  }

  .preview-column .video-frame {
    flex: 1;
    height: auto;
    min-height: 220px;
  }

  .hd-more-anchor {
    position: relative;
  }

  .hd-dropdown {
    position: absolute;
    top: calc(100% + 6px);
    right: 0;
    z-index: 330;
    min-width: 190px;
    background: #091322;
    border: 1px solid #1e4570;
    border-radius: 8px;
    padding: 4px;
    box-shadow: 0 14px 32px rgba(0, 0, 0, 0.7);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .hd-dd-item {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    text-align: left;
    background: transparent;
    border: none;
    color: #cbd5e1;
    font-size: 11px;
    font-weight: 600;
    padding: 7px 9px;
    border-radius: 6px;
    cursor: pointer;
  }

  .hd-dd-item:hover {
    background: #12284a;
    color: #ffffff;
  }

  .export-tab-switch {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 4px;
    background: #050b16;
    border: 1px solid #1a355d;
    border-radius: 8px;
    padding: 3px;
    flex-shrink: 0;
  }

  .ets-btn {
    background: transparent;
    border: none;
    color: #94a3b8;
    font-size: 11px;
    font-weight: 700;
    padding: 6px 8px;
    border-radius: 6px;
    cursor: pointer;
    transition: all 0.15s ease;
  }

  .ets-btn.active {
    background: linear-gradient(135deg, #0284c7, #2563eb);
    color: #ffffff;
  }

  .export-column .deck-basket-card {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .export-column .deck-slides-list {
    flex: 1;
    min-height: 140px;
    max-height: none;
  }

  .deck-progress-mini {
    flex-shrink: 0;
  }

  .presentation-player-card {
    background: #091322;
    border: 1px solid #1a355d;
    border-radius: 12px;
    overflow: hidden;
    display: flex;
    flex-direction: column;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.4);
  }

  .card-bar {
    padding: 10px 14px;
    background: linear-gradient(180deg, #0d1e38 0%, #0a172a 100%);
    border-bottom: 1px solid #1a355d;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .bar-title {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11px;
    font-weight: 700;
    color: #38bdf8;
    flex-shrink: 0;
  }

  .now-playing-badge {
    font-size: 10px;
    background-color: #0f2d4a;
    color: #38bdf8;
    border: 1px solid #0284c7;
    padding: 2px 8px;
    border-radius: 4px;
    font-weight: 600;
    min-width: 0;
    max-width: 72%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .video-frame {
    position: relative;
    overflow: hidden;
    height: 240px;
    background-color: #000000;
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .pres-video {
    width: 100%;
    height: 100%;
    object-fit: contain;
  }

  .pres-tel-canvas {
    position: absolute;
    pointer-events: none;
    z-index: 5;
  }

  .pres-hud-pill {
    position: absolute;
    top: 10px;
    left: 50%;
    transform: translateX(-50%);
    z-index: 10;
    background: rgba(8, 22, 42, 0.9);
    border: 1px solid #38bdf8;
    border-radius: 999px;
    padding: 4px 12px;
    font-size: 11px;
    font-weight: 800;
    color: #38bdf8;
    pointer-events: none;
  }

  .pres-hud-pill.replay {
    border-color: #22c55e;
    color: #4ade80;
  }

  .mock-pres-screen {
    text-align: center;
    color: #64748b;
  }

  .mock-pres-screen p {
    font-size: 13px;
    color: #93c5fd;
    margin: 8px 0 4px 0;
  }

  .mock-pres-screen span {
    font-size: 10px;
  }

  .pres-controls {
    padding: 8px 14px;
    background-color: #0a1628;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    border-top: 1px solid #1a355d;
  }

  .pres-ctrl-right {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .vol-ctrl-box {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    background: #081223;
    border: 1px solid #1a355d;
    border-radius: 5px;
    padding: 3px 7px;
  }

  .vol-mute-btn {
    background: transparent;
    border: none;
    color: #93c5fd;
    padding: 1px;
    display: inline-flex;
    align-items: center;
    cursor: pointer;
  }

  .vol-mute-btn.muted {
    color: #f87171;
  }

  .vol-range-slider {
    -webkit-appearance: none;
    appearance: none;
    width: 58px;
    min-width: 0;
    height: 4px;
    border-radius: 999px;
    background: linear-gradient(
      to right,
      #38bdf8 var(--vol-pct, 100%),
      rgba(148, 163, 184, 0.28) var(--vol-pct, 100%)
    );
    outline: none;
    cursor: pointer;
  }

  .vol-range-slider::-webkit-slider-thumb {
    -webkit-appearance: none;
    appearance: none;
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: #ffffff;
    border: 1.5px solid #38bdf8;
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.5);
    cursor: pointer;
  }

  .vol-range-slider::-moz-range-thumb {
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: #ffffff;
    border: 1.5px solid #38bdf8;
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.5);
    cursor: pointer;
  }

  .btn-pres-play {
    display: flex;
    align-items: center;
    gap: 6px;
    background: linear-gradient(135deg, #0284c7, #2563eb);
    color: #ffffff;
    border: 1px solid #38bdf8;
    padding: 6px 14px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 700;
    cursor: pointer;
    box-shadow: 0 0 10px rgba(2, 132, 199, 0.3);
    transition: all 0.15s ease;
  }

  .btn-pres-play:hover {
    background: linear-gradient(135deg, #0369a1, #1d4ed8);
  }

  .pres-counter {
    font-size: 11px;
    color: #93c5fd;
    font-family: monospace;
  }

  /* PLAYLIST ITEMS CARD */
  .playlist-items-card {
    flex: 1;
    background: #091322;
    border: 1px solid #1a355d;
    border-radius: 12px;
    padding: 12px;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.4);
  }

  .items-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 8px;
  }

  .title-wrap {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    font-weight: 700;
    color: #f0f6fc;
  }

  .drag-hint {
    font-size: 10px;
    color: #7dd3fc;
    opacity: 0.8;
  }

  .items-scroll {
    flex: 1;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .empty-playlist {
    text-align: center;
    padding: 32px 16px;
    color: #64748b;
  }

  .playlist-item-row {
    background-color: #0d1e38;
    border: 1px solid #1a355d;
    border-radius: 8px;
    padding: 7px 9px;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 5px;
    cursor: pointer;
    transition: all 0.2s cubic-bezier(0.16, 1, 0.3, 1);
  }

  .playlist-item-row:hover {
    background-color: #132a4e;
    border-color: #2563eb;
    transform: translateX(2px);
  }

  .playlist-item-row.active-row {
    border-color: #38bdf8;
    background: linear-gradient(90deg, #102e5c, #0d1e38);
    box-shadow: 0 0 14px rgba(56, 189, 248, 0.2);
  }

  .pir-top,
  .pir-bottom {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .pir-bottom {
    justify-content: space-between;
    padding-left: 20px;
  }

  .pir-meta {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-wrap: wrap;
    min-width: 0;
    flex: 1;
  }

  .item-order-box {
    width: 19px;
    height: 19px;
    background-color: #060b14;
    color: #38bdf8;
    font-size: 9.5px;
    font-weight: 800;
    border-radius: 4px;
    display: flex;
    align-items: center;
    justify-content: center;
    border: 1px solid #1a355d;
    flex-shrink: 0;
  }

  .item-title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 11px;
    font-weight: 600;
    color: #f0f6fc;
  }

  .item-cat {
    font-size: 8px;
    font-weight: 800;
    color: #ffffff;
    padding: 1px 5px;
    border-radius: 3px;
    flex-shrink: 0;
    white-space: nowrap;
  }

  .meta-time {
    font-family: monospace;
    font-size: 9.5px;
    color: #38bdf8;
    flex-shrink: 0;
    white-space: nowrap;
  }

  .meta-badge {
    font-size: 9px;
    background-color: #060b14;
    color: #93c5fd;
    border: 1px solid #1a355d;
    padding: 1px 5px;
    border-radius: 3px;
    white-space: nowrap;
  }

  .meta-freeze {
    font-size: 9px;
    color: #fbbf24;
    white-space: nowrap;
  }

  .item-actions {
    display: flex;
    align-items: center;
    gap: 3px;
    flex-shrink: 0;
  }

  .btn-order {
    background-color: #060b14;
    border: 1px solid #1a355d;
    color: #94a3b8;
    padding: 4px 6px;
    border-radius: 4px;
    cursor: pointer;
    transition: all 0.15s ease;
  }

  .btn-order:hover:not(:disabled) {
    color: #38bdf8;
    border-color: #38bdf8;
  }

  .btn-order:disabled {
    opacity: 0.3;
    cursor: not-allowed;
  }

  .btn-del {
    background-color: transparent;
    border: none;
    color: #64748b;
    padding: 4px 6px;
    cursor: pointer;
    transition: color 0.15s ease;
  }

  .btn-del:hover {
    color: #ef4444;
  }

  /* EXPORT CONFIG COLUMN */
  .export-column {
    display: flex;
    flex-direction: column;
    gap: 12px;
    overflow-y: auto;
    min-height: 0;
  }

  .interop-card {
    gap: 10px;
  }

  .interop-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }

  .btn-interop {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    background: #0d1e38;
    border: 1px solid #1e3a5f;
    color: #93c5fd;
    padding: 8px 10px;
    border-radius: 7px;
    font-size: 11px;
    font-weight: 700;
    cursor: pointer;
    transition: all 0.15s ease;
  }

  .btn-interop:hover {
    border-color: #38bdf8;
    color: #ffffff;
    background: #132c52;
  }

  .wm-export-box {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 8px 10px;
    background: #07101f;
    border: 1px solid #1a355d;
    border-radius: 8px;
  }

  .wm-box-hdr {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
  }

  .wm-box-actions {
    display: flex;
    gap: 6px;
  }

  .hidden {
    display: none;
  }

  .btn-interop-excel {
    grid-column: 1 / -1;
    background: rgba(16, 185, 129, 0.15);
    border-color: rgba(52, 211, 153, 0.45);
    color: #34d399;
  }

  .btn-interop-excel:hover {
    background: rgba(16, 185, 129, 0.28);
    border-color: #10b981;
  }

  .btn-interop-pdf {
    grid-column: 1 / -1;
    background: rgba(56, 189, 248, 0.15);
    border-color: rgba(56, 189, 248, 0.45);
    color: #38bdf8;
  }

  .btn-interop-pdf:hover {
    background: rgba(56, 189, 248, 0.28);
    border-color: #38bdf8;
  }

  .export-config-card {
    background: #091322;
    border: 1px solid #1a355d;
    border-radius: 12px;
    padding: 16px;
    display: flex;
    flex-direction: column;
    gap: 16px;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.4);
  }

  .config-header {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 13px;
    font-weight: 700;
    color: #38bdf8;
  }

  .mode-select-group {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .mode-option {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    background-color: #0d1e38;
    border: 1px solid #1a355d;
    padding: 10px 12px;
    border-radius: 10px;
    cursor: pointer;
    transition: all 0.2s ease;
  }

  .mode-option:hover {
    border-color: #2563eb;
    background-color: #122849;
  }

  .mode-option.selected {
    border-color: #38bdf8;
    background-color: rgba(56, 189, 248, 0.12);
    box-shadow: 0 0 16px rgba(56, 189, 248, 0.15);
  }

  .mode-option input {
    margin-top: 3px;
    accent-color: #38bdf8;
  }

  .mode-text {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .mode-title {
    font-size: 12px;
    font-weight: 700;
    color: #f0f6fc;
  }

  .mode-desc {
    font-size: 10px;
    line-height: 1.4;
    color: #94a3b8;
  }

  .options-checklist {
    background-color: #0a1628;
    border: 1px solid #1a355d;
    border-radius: 8px;
    padding: 12px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .check-label {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 11px;
    font-weight: 600;
    color: #f0f6fc;
    cursor: pointer;
  }

  .check-label input {
    accent-color: #38bdf8;
  }

  .res-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .res-title {
    font-size: 11px;
    color: #94a3b8;
  }

  .res-buttons {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 6px;
  }

  .btn-res {
    background-color: #0d1e38;
    border: 1px solid #1a355d;
    color: #94a3b8;
    padding: 4px 8px;
    border-radius: 4px;
    font-size: 10px;
    font-weight: 600;
    cursor: pointer;
    transition: all 0.15s ease;
  }

  .btn-res.active {
    background-color: #0284c7;
    border-color: #38bdf8;
    color: #ffffff;
    box-shadow: 0 0 8px rgba(56, 189, 248, 0.4);
  }

  /* PROGRESS */
  .progress-wrap {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .progress-bar-bg {
    height: 6px;
    background-color: #060b14;
    border: 1px solid #1a355d;
    border-radius: 3px;
    overflow: hidden;
  }

  .progress-bar-fill {
    height: 100%;
    background: linear-gradient(90deg, #0284c7, #38bdf8);
    transition: width 0.3s;
    box-shadow: 0 0 10px rgba(56, 189, 248, 0.5);
  }

  .progress-meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 10px;
  }

  .progress-meta-right {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .btn-cancel-export {
    background: rgba(220, 38, 38, 0.2);
    border: 1px solid rgba(239, 68, 68, 0.65);
    color: #fca5a5;
    font-size: 9.5px;
    font-weight: 700;
    padding: 2px 7px;
    border-radius: 4px;
    cursor: pointer;
  }

  .btn-cancel-export:hover:not(:disabled) {
    background: #dc2626;
    color: #ffffff;
  }

  .btn-cancel-export:disabled {
    opacity: 0.55;
    cursor: not-allowed;
  }

  .status-msg {
    color: #94a3b8;
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pct-num {
    font-family: monospace;
    font-weight: 700;
    color: #38bdf8;
  }

  .success-box {
    display: flex;
    align-items: center;
    gap: 8px;
    background-color: rgba(16, 185, 129, 0.15);
    border: 1px solid rgba(16, 185, 129, 0.3);
    color: #34d399;
    padding: 8px 12px;
    border-radius: 6px;
    font-size: 11px;
  }

  .btn-render-action {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    background: linear-gradient(135deg, #0284c7, #2563eb);
    color: #ffffff;
    border: 1px solid #38bdf8;
    padding: 12px;
    border-radius: 8px;
    font-size: 13px;
    font-weight: 700;
    cursor: pointer;
    transition: all 0.2s cubic-bezier(0.16, 1, 0.3, 1);
    box-shadow: 0 4px 18px rgba(2, 132, 199, 0.35);
  }

  .btn-render-action:hover:not(:disabled) {
    background: linear-gradient(135deg, #0369a1, #1d4ed8);
    transform: translateY(-1px);
    box-shadow: 0 8px 24px rgba(2, 132, 199, 0.5);
  }

  .btn-render-action:disabled {
    opacity: 0.6;
    cursor: not-allowed;
  }

  @media (max-width: 1120px) {
    .playlist-export-hub {
      overflow-y: auto;
      height: auto;
      min-height: 100%;
    }

    .hub-grid {
      grid-template-columns: 1fr;
      overflow: visible;
      padding: 12px;
    }

    .clips-source-column,
    .preview-column,
    .playlist-items-card,
    .export-column {
      overflow: visible;
    }

    .video-frame {
      height: auto;
      aspect-ratio: 16 / 9;
      max-height: 320px;
    }
  }

  @media (max-width: 640px) {
    .interop-grid {
      grid-template-columns: 1fr;
    }

    .playlist-item-row {
      flex-wrap: wrap;
      gap: 8px;
    }

    .res-row {
      flex-wrap: wrap;
      gap: 8px;
    }
  }

  .match-pill-tag {
    font-size: 9.5px;
    font-weight: 800;
    padding: 1px 6px;
    border-radius: 4px;
    background: #0f766e;
    color: #ccfbf1;
    max-width: 140px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta-lbl-pill {
    font-size: 9.5px;
    font-weight: 700;
    padding: 1px 6px;
    border-radius: 4px;
    background: #1e293b;
    border: 1px solid #334155;
    color: #cbd5e1;
  }

  .btn-tel-toggle {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 7px;
    border-radius: 5px;
    font-size: 10px;
    font-weight: 700;
    background: #0f172a;
    border: 1px solid #334155;
    color: #94a3b8;
    cursor: pointer;
  }

  .btn-tel-toggle.active {
    background: rgba(2, 132, 199, 0.22);
    border-color: #38bdf8;
    color: #38bdf8;
  }

  .items-hdr-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .btn-select-all,
  .btn-to-deck {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 10px;
    font-weight: 700;
    padding: 4px 8px;
    border-radius: 5px;
    cursor: pointer;
    border: 1px solid #1e3b68;
    background: #0b172a;
    color: #93c5fd;
  }

  .btn-to-deck {
    background: #0284c7;
    border-color: #38bdf8;
    color: #ffffff;
  }

  .clip-check-box {
    accent-color: #38bdf8;
    cursor: pointer;
    flex-shrink: 0;
  }

  .deck-basket-card {
    gap: 10px;
  }

  .deck-top-bar {
    display: flex;
    align-items: center;
    gap: 5px;
  }

  .deck-select {
    flex: 1;
    min-width: 0;
    background: #060b14;
    border: 1px solid #1e3b68;
    color: #f8fafc;
    font-size: 12px;
    font-weight: 700;
    padding: 5px 8px;
    border-radius: 6px;
  }

  .deck-icon-btn {
    background: #0b172a;
    border: 1px solid #1e3b68;
    color: #cbd5e1;
    border-radius: 6px;
    padding: 5px 7px;
    display: inline-flex;
    align-items: center;
    cursor: pointer;
  }

  .deck-icon-btn:hover:not(:disabled),
  .deck-icon-btn.active {
    border-color: #38bdf8;
    color: #ffffff;
    background: #12294a;
  }

  .deck-icon-btn.danger:hover:not(:disabled),
  .deck-icon-btn.danger.active {
    border-color: #ef4444;
    color: #fca5a5;
    background: rgba(127, 29, 29, 0.35);
  }

  .deck-icon-btn:disabled {
    opacity: 0.35;
    cursor: not-allowed;
  }

  .deck-inline-form {
    display: flex;
    align-items: center;
    gap: 5px;
    padding: 6px 7px;
    background: #07101f;
    border: 1px solid #1e3b68;
    border-radius: 7px;
  }

  .dif-input {
    flex: 1;
    min-width: 0;
    background: #050b16;
    border: 1px solid #244476;
    border-radius: 5px;
    color: #f8fafc;
    font-size: 11px;
    font-weight: 600;
    padding: 4px 7px;
    outline: none;
  }

  .dif-input:focus {
    border-color: #38bdf8;
  }

  .dif-confirm-text {
    flex: 1;
    min-width: 0;
    font-size: 11px;
    font-weight: 700;
    color: #fca5a5;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dif-btn {
    background: #0f172a;
    border: 1px solid #243b61;
    color: #cbd5e1;
    font-size: 10.5px;
    font-weight: 700;
    padding: 4px 8px;
    border-radius: 5px;
    cursor: pointer;
    white-space: nowrap;
  }

  .dif-btn.primary {
    background: #0284c7;
    border-color: #38bdf8;
    color: #ffffff;
  }

  .dif-btn.primary:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .dif-btn.danger {
    background: #dc2626;
    border-color: #ef4444;
    color: #ffffff;
  }

  .deck-title-card-toggle {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 7px;
    background: #07101f;
    border: 1px solid #1a355d;
    border-radius: 8px;
    padding: 8px 10px;
  }

  .dtct-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    cursor: pointer;
  }

  .deck-title-card-toggle input[type="checkbox"] {
    accent-color: #38bdf8;
    width: 16px;
    height: 16px;
    flex-shrink: 0;
    cursor: pointer;
  }

  .dtct-dur-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding-top: 6px;
    border-top: 1px solid rgba(30, 59, 104, 0.55);
  }

  .dtct-dur-lbl {
    font-size: 10px;
    font-weight: 600;
    color: #94a3b8;
  }

  .dtct-dur-pills {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .dtct-dur-pill {
    background: #0b172a;
    border: 1px solid #1e3b68;
    color: #93c5fd;
    font-size: 10px;
    font-weight: 700;
    padding: 2px 8px;
    border-radius: 4px;
    cursor: pointer;
  }

  .dtct-dur-pill.active {
    background: #0284c7;
    border-color: #38bdf8;
    color: #ffffff;
  }

  .dtct-text {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .dtct-text strong {
    font-size: 11px;
    color: #f1f5f9;
  }

  .dtct-text span {
    font-size: 9.5px;
    color: #94a3b8;
  }

  .deck-slides-list {
    max-height: 195px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 4px;
    background: #050b16;
    border: 1px solid #1a355d;
    border-radius: 7px;
    padding: 6px;
  }

  .deck-empty-hint {
    font-size: 10.5px;
    color: #94a3b8;
    padding: 8px 4px;
    line-height: 1.45;
  }

  .deck-auto-title-row {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    text-align: left;
    background: rgba(14, 116, 144, 0.14);
    border: 1px dashed rgba(56, 189, 248, 0.4);
    border-radius: 5px;
    padding: 3px 6px;
    cursor: pointer;
    transition: background 0.15s ease;
  }

  .deck-auto-title-row:hover {
    background: rgba(14, 116, 144, 0.28);
  }

  .dat-badge {
    font-size: 8px;
    font-weight: 800;
    padding: 1px 5px;
    border-radius: 3px;
    background: #0e7490;
    color: #e0f2fe;
    flex-shrink: 0;
    white-space: nowrap;
  }

  .dat-info {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 9.5px;
    font-weight: 600;
    color: #7dd3fc;
  }

  .deck-slide-row {
    display: flex;
    align-items: center;
    gap: 5px;
    background: #091529;
    border: 1px solid #183259;
    border-radius: 5px;
    padding: 4px 6px;
    cursor: pointer;
    transition: all 0.15s ease;
  }

  .deck-slide-row:hover {
    border-color: #2563eb;
    background: #102442;
  }

  .deck-slide-row.active-row {
    border-color: #38bdf8;
    background: linear-gradient(90deg, #102e5c, #091529);
    box-shadow: 0 0 10px rgba(56, 189, 248, 0.18);
  }

  .deck-kind-badge {
    font-size: 8px;
    font-weight: 800;
    padding: 1px 5px;
    border-radius: 3px;
    background: #1e3a8a;
    color: #bfdbfe;
    flex-shrink: 0;
  }

  .deck-kind-badge.kind-title {
    background: #7c2d12;
    color: #fed7aa;
  }

  .deck-kind-badge.kind-image {
    background: #065f46;
    color: #a7f3d0;
  }

  .deck-slide-title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 10.5px;
    font-weight: 600;
    color: #e2e8f0;
  }

  .deck-insert-bar,
  .deck-bottom-ctas {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 6px;
  }

  .deck-bottom-ctas {
    grid-template-columns: 1fr 1fr;
  }

  .deck-ins-btn,
  .btn-deck-pres,
  .btn-deck-merge {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    font-size: 10.5px;
    font-weight: 700;
    padding: 6px 8px;
    border-radius: 6px;
    cursor: pointer;
    border: 1px solid #1e3b68;
    background: #0b172a;
    color: #cbd5e1;
  }

  .btn-deck-pres {
    background: #0d1e38;
    border-color: #38bdf8;
    color: #7dd3fc;
  }

  .btn-deck-merge {
    background: linear-gradient(135deg, #0284c7, #2563eb);
    border-color: #38bdf8;
    color: #ffffff;
  }

  .deck-title-form {
    display: flex;
    flex-direction: column;
    gap: 6px;
    background: #07101f;
    border: 1px solid #1e3b68;
    border-radius: 7px;
    padding: 8px;
  }

  .dtf-input {
    background: #040912;
    border: 1px solid #1e3b68;
    color: #f8fafc;
    font-size: 11px;
    padding: 5px 8px;
    border-radius: 5px;
  }

  .dtf-actions {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 6px;
  }

  /* SORT DROPDOWNS */
  .sort-dd-anchor {
    position: relative;
  }

  .sort-dd-btn {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    background: #0b172a;
    border: 1px solid #1e3b68;
    color: #93c5fd;
    padding: 4px 6px;
    border-radius: 5px;
    cursor: pointer;
  }

  .sort-dd-btn:hover,
  .sort-dd-btn.active {
    border-color: #38bdf8;
    color: #ffffff;
    background: #12294a;
  }

  .sort-dd-menu {
    position: absolute;
    top: calc(100% + 5px);
    right: 0;
    z-index: 340;
    min-width: 196px;
    background: #091322;
    border: 1px solid #1e4570;
    border-radius: 8px;
    padding: 4px;
    box-shadow: 0 12px 28px rgba(0, 0, 0, 0.72);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .sort-dd-menu.left-align {
    right: auto;
    left: -46px;
  }

  .sort-dd-item {
    width: 100%;
    text-align: left;
    background: transparent;
    border: none;
    color: #cbd5e1;
    font-size: 10.5px;
    font-weight: 600;
    padding: 6px 8px;
    border-radius: 5px;
    cursor: pointer;
  }

  .sort-dd-item:hover {
    background: #12284a;
    color: #ffffff;
  }

  .sort-dd-item.active {
    background: rgba(2, 132, 199, 0.28);
    color: #38bdf8;
  }

  /* LIVE WATERMARK OVERLAY IN PREVIEW */
  .pres-wm-layer {
    position: absolute;
    pointer-events: none;
    z-index: 6;
  }

  .pres-live-watermark {
    position: absolute;
    max-width: 110px;
    max-height: 22%;
    object-fit: contain;
    pointer-events: none;
    filter: drop-shadow(0 2px 6px rgba(0, 0, 0, 0.7));
  }

  .pres-live-watermark.pos-top-right {
    top: 3%;
    right: 2.5%;
  }

  .pres-live-watermark.pos-top-left {
    top: 3%;
    left: 2.5%;
  }

  .pres-live-watermark.pos-bottom-right {
    bottom: 3%;
    right: 2.5%;
  }

  .pres-live-watermark.pos-bottom-left {
    bottom: 3%;
    left: 2.5%;
  }

  /* CLIP TITLE CARD & NON-CLIP SLIDE PREVIEW */
  .pres-clip-title-card {
    position: absolute;
    inset: 0;
    z-index: 12;
    background: radial-gradient(circle at 50% 25%, #0f2447 0%, #040812 90%);
    padding: 20px 26px;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 10px;
    border: 2px solid rgba(56, 189, 248, 0.2);
  }

  .pctc-top-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .pctc-match {
    font-size: 11px;
    font-weight: 800;
    letter-spacing: 0.05em;
    color: #93c5fd;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pctc-countdown {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-size: 10px;
    font-weight: 800;
    color: #38bdf8;
    background: rgba(15, 23, 42, 0.85);
    border: 1px solid rgba(56, 189, 248, 0.4);
    border-radius: 999px;
    padding: 3px 8px;
    flex-shrink: 0;
  }

  .pctc-skip {
    background: #0284c7;
    border: none;
    color: #ffffff;
    font-size: 9.5px;
    font-weight: 700;
    padding: 2px 7px;
    border-radius: 999px;
    cursor: pointer;
  }

  .pctc-pill-row {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .pctc-cat {
    font-size: 11px;
    font-weight: 800;
    color: #ffffff;
    padding: 3px 10px;
    border-radius: 6px;
  }

  .pctc-clock {
    font-family: monospace;
    font-size: 12px;
    font-weight: 800;
    color: #38bdf8;
  }

  .pctc-title {
    font-size: clamp(18px, 2.4vw, 26px);
    font-weight: 900;
    color: #f8fafc;
    line-height: 1.25;
  }

  .pctc-footer {
    font-size: 12px;
    font-weight: 600;
    color: #cbd5e1;
    margin-top: 4px;
  }

  .pres-nonclip-stage {
    width: 100%;
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    text-align: center;
    gap: 10px;
    padding: 24px;
  }

  .pres-nonclip-stage h3 {
    margin: 0;
    font-size: 22px;
    font-weight: 900;
    color: #f8fafc;
  }

  .pres-nonclip-stage p {
    margin: 0;
    font-size: 13px;
    font-weight: 600;
    color: #93c5fd;
  }

  .pres-title-logo {
    max-width: 64px;
    max-height: 64px;
    object-fit: contain;
  }

  .pres-image-stage {
    position: relative;
    width: 100%;
    height: 100%;
    display: flex;
    align-items: center;
    justify-content: center;
    background: #040812;
  }

  .pres-image-stage img {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
  }

  .pres-img-caption {
    position: absolute;
    bottom: 0;
    left: 0;
    right: 0;
    padding: 8px 14px;
    background: rgba(4, 8, 18, 0.88);
    color: #f8fafc;
    font-size: 11px;
    font-weight: 700;
    text-align: center;
  }

  .vf-editor-box {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 8px 10px;
    background: #07101f;
    border: 1px solid #1e3b68;
    border-radius: 8px;
  }

  .vf-editor-hdr {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    flex-wrap: wrap;
  }

  .vf-editor-body {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    flex-wrap: wrap;
  }

  .vf-preview-canvas {
    width: 118px;
    aspect-ratio: 9 / 16;
    border-radius: 6px;
    border: 1px solid #334155;
    flex-shrink: 0;
    background: #0b1528;
  }

  .vf-controls-col {
    flex: 1;
    min-width: 180px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .vf-presets,
  .vf-logo-row,
  .vf-checks-row {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-wrap: wrap;
  }

  .vf-preset-chip {
    display: inline-flex;
    align-items: center;
    border-radius: 5px;
    border: 1px solid #1e3b68;
    background: #0b1730;
    overflow: hidden;
  }

  .vf-preset-chip.active {
    border-color: #38bdf8;
    background: rgba(2, 132, 199, 0.25);
  }

  .vf-preset-apply {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 3px 7px;
    border: none;
    background: transparent;
    color: #cbd5e1;
    font-size: 10px;
    font-weight: 700;
    cursor: pointer;
  }

  .vf-preset-chip.active .vf-preset-apply {
    color: #ffffff;
  }

  .vf-preset-dot {
    width: 7px;
    height: 7px;
    border-radius: 999px;
    border: 1px solid rgba(255, 255, 255, 0.35);
    flex-shrink: 0;
  }

  .vf-preset-del {
    border: none;
    border-left: 1px solid rgba(148, 163, 184, 0.22);
    background: transparent;
    color: #94a3b8;
    font-size: 11px;
    font-weight: 700;
    padding: 2px 5px;
    cursor: pointer;
  }

  .vf-preset-del:hover {
    color: #fca5a5;
    background: rgba(239, 68, 68, 0.16);
  }

  .vf-preset-add {
    font-size: 10px;
    padding: 3px 7px;
  }

  .vf-save-preset-row {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .vf-preset-input {
    flex: 1;
    min-width: 0;
    padding: 4px 6px;
    border-radius: 5px;
    border: 1px solid #243b61;
    background: #0b1730;
    color: #f8fafc;
    font-size: 10.5px;
    outline: none;
  }

  .vf-preset-input:focus {
    border-color: #38bdf8;
  }

  .vf-mini-lbl {
    font-size: 10px;
    font-weight: 600;
    color: #94a3b8;
  }

  .vf-two-col {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px;
  }

  .vf-field {
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 10px;
    font-weight: 600;
    color: #94a3b8;
  }

  .vf-field input[type="text"] {
    width: 100%;
    padding: 4px 6px;
    border-radius: 5px;
    border: 1px solid #1e3b68;
    background: #0b1730;
    color: #f8fafc;
    font-size: 11px;
    outline: none;
  }

  .vf-field input[type="text"]:focus {
    border-color: #38bdf8;
  }

  .vf-check {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 10px;
    color: #cbd5e1;
    cursor: pointer;
  }

  .vf-check input[type="checkbox"] {
    accent-color: #38bdf8;
  }

  .vf-colors-row {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 4px;
  }

  .vf-color-chip {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 3px 5px;
    border-radius: 5px;
    border: 1px solid #1e3b68;
    background: #0b1730;
    font-size: 10px;
    color: #cbd5e1;
    cursor: pointer;
  }

  .vf-color-chip input[type="color"] {
    width: 18px;
    height: 18px;
    border: none;
    background: transparent;
    padding: 0;
    cursor: pointer;
  }
</style>
