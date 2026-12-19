import { invoke } from '@tauri-apps/api/core';
import type { ChromaFloorConfig, FreezeStop, SpeedSegment, VideoTagEvent } from '$lib/types';
import { renderDrawingsToDataUrl, renderDrawingsToRgba } from '$lib/export/telestrationRenderer';
import type { WatermarkExportPayload } from '$lib/export/watermark';

export interface FreezeStopExportPayload {
  time: number;
  duration: number;
  overlay_base64: string | null;
}

export interface SpeedSegmentExportPayload {
  start_sec: number;
  end_sec: number;
  rate: number;
}

export function getEffectiveFreezeStopsForTag(
  tag: Pick<VideoTagEvent, 'startTime' | 'endTime' | 'freezeStops' | 'freezeTimestamp' | 'pauseDuration'>,
  fallbackPauseDuration?: number
): FreezeStop[] {
  const start = tag.startTime;
  const end = Math.max(start + 0.2, tag.endTime);

  if (tag.freezeStops && tag.freezeStops.length > 0) {
    const valid = tag.freezeStops
      .filter((s) => s.duration >= 0.2)
      .map((s) => ({
        ...s,
        time: Math.max(start, Math.min(end, s.time)),
      }))
      .sort((a, b) => a.time - b.time);

    const deduped: FreezeStop[] = [];
    for (const stop of valid) {
      const prev = deduped[deduped.length - 1];
      if (prev && Math.abs(stop.time - prev.time) <= 0.05) {
        continue;
      }
      deduped.push(stop);
    }
    return deduped;
  }

  const pd = tag.pauseDuration ?? fallbackPauseDuration ?? 3.0;
  if (pd >= 0.2) {
    const rawTime = tag.freezeTimestamp ?? (start + end) / 2;
    return [
      {
        id: 'legacy-freeze',
        time: Math.max(start, Math.min(end, rawTime)),
        duration: pd,
        label: 'Jeda Freeze',
      },
    ];
  }

  return [];
}

/**
 * Clamp, sort, and resolve non-overlapping speed segments within a clip's [startTime, endTime].
 */
export function getEffectiveSpeedSegmentsForTag(
  tag: Pick<VideoTagEvent, 'startTime' | 'endTime' | 'speedSegments'>
): SpeedSegment[] {
  const start = tag.startTime;
  const end = Math.max(start + 0.2, tag.endTime);
  const raw = tag.speedSegments;
  if (!raw || raw.length === 0) return [];

  const valid = raw
    .map((s) => ({
      ...s,
      startTime: Math.max(start, Math.min(end, s.startTime)),
      endTime: Math.max(start, Math.min(end, s.endTime)),
      rate: Math.max(0.25, Math.min(4.0, Number(s.rate) || 1.0)),
    }))
    .filter((s) => s.endTime - s.startTime >= 0.15 && Math.abs(s.rate - 1.0) > 0.02)
    .sort((a, b) => a.startTime - b.startTime);

  const nonOverlapping: SpeedSegment[] = [];
  for (const seg of valid) {
    const prev = nonOverlapping[nonOverlapping.length - 1];
    if (prev && seg.startTime < prev.endTime) {
      const trimmedStart = prev.endTime;
      if (seg.endTime - trimmedStart >= 0.15) {
        nonOverlapping.push({ ...seg, startTime: trimmedStart });
      }
      continue;
    }
    nonOverlapping.push(seg);
  }
  return nonOverlapping;
}

export function toSpeedSegmentsExportPayload(
  tag: Pick<VideoTagEvent, 'startTime' | 'endTime' | 'speedSegments'>
): SpeedSegmentExportPayload[] {
  return getEffectiveSpeedSegmentsForTag(tag).map((s) => ({
    start_sec: s.startTime,
    end_sec: s.endTime,
    rate: s.rate,
  }));
}

/**
 * Estimate total rendered output duration in seconds (moving segments scaled by speed + freeze durations + optional clean replay).
 */
export function estimateClipRenderedDuration(
  tag: Pick<
    VideoTagEvent,
    'startTime' | 'endTime' | 'freezeStops' | 'freezeTimestamp' | 'pauseDuration' | 'speedSegments' | 'appendCleanReplay'
  >,
  includeTelestration: boolean
): number {
  const base = Math.max(0.2, tag.endTime - tag.startTime);
  const segs = getEffectiveSpeedSegmentsForTag(tag);
  let movingDur = base;
  for (const seg of segs) {
    const span = Math.max(0, seg.endTime - seg.startTime);
    movingDur += span / seg.rate - span;
  }
  if (!includeTelestration) return movingDur;
  const stops = getEffectiveFreezeStopsForTag(tag, tag.pauseDuration ?? 3.0);
  const freeze = stops.reduce((s, st) => s + st.duration, 0);
  return movingDur + freeze + (tag.appendCleanReplay ? base : 0);
}

/**
 * Render an animated telestration PNG sequence into a temp directory for `burn_animated_telestration_clip_ffmpeg`.
 * Cleans up the directory automatically if rendering fails partway through.
 */
export async function exportAnimatedTelestrationFrames(opts: {
  tag: Pick<
    VideoTagEvent,
    'startTime' | 'endTime' | 'drawings' | 'voiceoverTranscript' | 'subtitleCues' | 'burnSubtitle'
  >;
  width: number;
  height: number;
  chromaConfig?: ChromaFloorConfig | null;
  fps?: number;
  prefix?: string;
}): Promise<{ seqDir: string; overlayFps: number }> {
  const { tag, width, height, chromaConfig, prefix = 'futsaltag_anim' } = opts;
  const clipDur = Math.max(0.4, tag.endTime - tag.startTime);
  const overlayFps = opts.fps ?? (clipDur <= 15 ? 15 : 12);
  const totalFrames = Math.max(2, Math.ceil(clipDur * overlayFps));
  const tempDir = await invoke<string>('get_temp_dir');
  const sep = tempDir.endsWith('/') || tempDir.endsWith('\\') ? '' : '/';
  const seqDir = `${tempDir}${sep}${prefix}_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`;

  try {
    for (let fi = 0; fi < totalFrames; fi++) {
      const t = Math.min(tag.endTime, tag.startTime + fi / overlayFps);
      if (fi % 4 === 0) {
        await new Promise<void>((r) => setTimeout(r, 0));
      }
      const pngBase64 = renderDrawingsToDataUrl(tag.drawings || [], width, height, t, {
        chromaConfig,
        clipStartTime: tag.startTime,
        clipEndTime: tag.endTime,
        subtitleText: tag.voiceoverTranscript,
        subtitleCues: tag.subtitleCues,
        burnSubtitle: tag.burnSubtitle,
      });
      await invoke<string>('save_overlay_frame_png', {
        dirPath: seqDir,
        frameIndex: fi + 1,
        pngBase64,
      });
    }
    return { seqDir, overlayFps };
  } catch (err) {
    await invoke('cleanup_temp_dir', { dirPath: seqDir }).catch(() => {});
    throw err;
  }
}

export async function burnAnimatedTelestrationPipe(opts: {
  inputPath: string;
  outputPath: string;
  startSec: number;
  durationSec: number;
  overlayWidth: number;
  overlayHeight: number;
  overlayFps: number;
  targetHeight: number | null;
  freezeSec: number | null;
  pauseDuration: number;
  freezeOverlayBase64: string | null;
  cameraZoom?: [number, number, number] | null;
  voiceoverBase64?: string | null;
  freezeStops?: FreezeStopExportPayload[] | null;
  appendCleanReplay?: boolean;
  speedSegments?: SpeedSegmentExportPayload[] | null;
  watermark?: WatermarkExportPayload | null;
  renderFrameRgba?: (
    frameIdx: number,
    t: number,
    canvas: HTMLCanvasElement
  ) => Uint8Array | null | Promise<Uint8Array | null>;
  tag?: Pick<
    VideoTagEvent,
    'startTime' | 'endTime' | 'drawings' | 'voiceoverTranscript' | 'subtitleCues' | 'burnSubtitle'
  >;
  chromaConfig?: ChromaFloorConfig | null;
  isCancelled?: () => boolean;
  onProgress?: (frameIdx: number, totalFrames: number) => void | Promise<void>;
}): Promise<string> {
  const dur = Math.max(0.4, opts.durationSec);
  const fps = opts.overlayFps;
  const totalFrames = Math.max(2, Math.ceil(dur * fps));
  const sessionId = await invoke<string>('start_animated_overlay_pipe', {
    inputPath: opts.inputPath,
    startSec: opts.startSec,
    durationSec: dur,
    overlayWidth: opts.overlayWidth,
    overlayHeight: opts.overlayHeight,
    overlayFps: fps,
    targetHeight: opts.targetHeight,
  });

  const canvas = document.createElement('canvas');
  canvas.width = opts.overlayWidth;
  canvas.height = opts.overlayHeight;

  try {
    for (let fi = 0; fi < totalFrames; fi++) {
      if (opts.isCancelled?.()) {
        throw new Error('Ekspor dibatalkan oleh pengguna.');
      }
      const endSec = opts.startSec + dur;
      const t = Math.min(endSec, opts.startSec + fi / fps);
      if (fi % 4 === 0) {
        await new Promise<void>((r) => setTimeout(r, 0));
      }
      await opts.onProgress?.(fi, totalFrames);

      let rgba: Uint8Array | null = null;
      if (opts.renderFrameRgba) {
        rgba = await opts.renderFrameRgba(fi, t, canvas);
      } else if (opts.tag) {
        rgba = renderDrawingsToRgba(
          opts.tag.drawings || [],
          opts.overlayWidth,
          opts.overlayHeight,
          t,
          {
            chromaConfig: opts.chromaConfig,
            clipStartTime: opts.tag.startTime,
            clipEndTime: opts.tag.endTime,
            subtitleText: opts.tag.voiceoverTranscript,
            subtitleCues: opts.tag.subtitleCues,
            burnSubtitle: opts.tag.burnSubtitle,
          },
          canvas
        );
      }
      if (!rgba) {
        throw new Error(`Gagal merender frame overlay RGBA #${fi + 1}.`);
      }

      await invoke('write_animated_overlay_frame', rgba, {
        headers: { 'x-session-id': sessionId },
      });
    }

    return await invoke<string>('finish_animated_overlay_pipe', {
      sessionId,
      outputPath: opts.outputPath,
      freezeSec: opts.freezeSec,
      pauseDuration: opts.pauseDuration,
      freezeOverlayBase64: opts.freezeOverlayBase64,
      cameraZoom: opts.cameraZoom ?? null,
      voiceoverBase64: opts.voiceoverBase64 ?? null,
      freezeStops: opts.freezeStops && opts.freezeStops.length > 0 ? opts.freezeStops : null,
      appendCleanReplay: opts.appendCleanReplay ?? false,
      speedSegments: opts.speedSegments && opts.speedSegments.length > 0 ? opts.speedSegments : null,
      watermark: opts.watermark ?? null,
    });
  } catch (err) {
    await invoke('abort_animated_overlay_pipe', { sessionId }).catch(() => {});
    throw err;
  }
}
