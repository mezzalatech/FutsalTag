import { invoke } from '@tauri-apps/api/core';
import type {
  ChromaFloorConfig,
  DrawingElement,
  FreezeStop,
  PlayerSilhouetteMask,
  Point2D,
  SpeedSegment,
  VideoTagEvent,
} from '$lib/types';
import {
  isFloorElType,
  renderDrawingsToDataUrl,
  renderDrawingsToRgba,
} from '$lib/export/telestrationRenderer';
import { resolveClipHomographyAtTime } from '$lib/pitch/homographyCalibration';
import {
  checkSegModelStatus,
  segmentPlayersInFrameOnnx,
  segmentPlayersRangeOnnx,
} from '$lib/tracking/multiPlayerTracker';
import type { WatermarkExportPayload } from '$lib/export/watermark';

export interface ClipSilhouetteContext {
  getMaskAtTime: (t: number) => PlayerSilhouetteMask | null;
  maskCount: number;
}

let cachedSegModelAvailable: boolean | null = null;

async function isSegModelAvailable(): Promise<boolean> {
  if (cachedSegModelAvailable !== null) return cachedSegModelAvailable;
  try {
    const status = await checkSegModelStatus();
    cachedSegModelAvailable = Boolean(status.available);
    return cachedSegModelAvailable;
  } catch {
    return false;
  }
}

export async function prepareClipAiSilhouetteMasks(opts: {
  inputPath: string | null;
  startTime: number;
  endTime: number;
  drawings: DrawingElement[];
  chromaConfig?: ChromaFloorConfig | null;
  isAnimated: boolean;
  overlayFps: number;
  freezeStops?: FreezeStop[];
  hasCourtPanning?: boolean;
  onStatus?: (msg: string) => void;
  isCancelled?: () => boolean;
}): Promise<ClipSilhouetteContext> {
  const emptyCtx: ClipSilhouetteContext = { getMaskAtTime: () => null, maskCount: 0 };
  if (
    !opts.inputPath ||
    !opts.chromaConfig?.enabled ||
    (opts.chromaConfig.mode ?? 'ai-silhouette') !== 'ai-silhouette'
  ) {
    return emptyCtx;
  }
  const floorElements = opts.drawings.filter((d) => d.isChromaFloor ?? isFloorElType(d.type));
  if (floorElements.length === 0) return emptyCtx;
  if (!(await isSegModelAvailable())) return emptyCtx;

  const masks: PlayerSilhouetteMask[] = [];
  if (opts.isAnimated) {
    let segStart = opts.endTime;
    let segEnd = opts.startTime;
    const floorRois: [number, number, number, number][] = [];
    const pad = 0.08;
    for (const el of floorElements) {
      const s = typeof el.timeStart === 'number' ? el.timeStart : opts.startTime;
      const e = typeof el.timeEnd === 'number' ? el.timeEnd : opts.endTime;
      if (s < segStart) segStart = s;
      if (e > segEnd) segEnd = e;

      if (!opts.hasCourtPanning) {
        const pts: Point2D[] = [
          ...(el.points ?? []),
          ...(el.keyframes ?? []).map((k) => ({ x: k.x, y: k.y })),
          ...Object.values(el.pointTracks ?? {})
            .flat()
            .map((k) => ({ x: k.x, y: k.y })),
        ];
        if (pts.length > 0) {
          let minX = 1;
          let minY = 1;
          let maxX = 0;
          let maxY = 0;
          for (const pt of pts) {
            if (pt.x < minX) minX = pt.x;
            if (pt.y < minY) minY = pt.y;
            if (pt.x > maxX) maxX = pt.x;
            if (pt.y > maxY) maxY = pt.y;
          }
          floorRois.push([
            Math.max(0, minX - pad),
            Math.max(0, minY - pad),
            Math.min(1, maxX + pad),
            Math.min(1, maxY + pad),
          ]);
        }
      }
    }
    segStart = Math.max(opts.startTime, segStart - 0.15);
    segEnd = Math.min(opts.endTime, Math.max(segStart + 0.3, segEnd + 0.15));

    opts.onStatus?.('Memproses AI Siluet Pemain (YOLO26-S Seg ONNX)...');
    let unlistenSeg: (() => void) | null = null;
    try {
      if (typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window) {
        const { listen } = await import('@tauri-apps/api/event');
        unlistenSeg = await listen<{ current: number; total: number }>('seg-progress', (ev) => {
          if (!opts.isCancelled?.()) {
            opts.onStatus?.(`Memproses AI Siluet Pemain (${ev.payload.current}/${ev.payload.total} frame)...`);
          }
        });
      }
      const res = await segmentPlayersRangeOnnx(
        opts.inputPath,
        segStart,
        segEnd,
        Math.min(15, opts.overlayFps),
        opts.hasCourtPanning ? undefined : floorRois,
        12
      );
      masks.push(...res);
    } finally {
      unlistenSeg?.();
    }
  } else {
    const stops = opts.freezeStops ?? [];
    const seenTimes: number[] = [];
    for (let i = 0; i < stops.length; i++) {
      if (opts.isCancelled?.()) {
        throw new Error('Ekspor dibatalkan oleh pengguna.');
      }
      const t = stops[i].time;
      if (seenTimes.some((prev) => Math.abs(prev - t) <= 0.05)) continue;
      seenTimes.push(t);
      opts.onStatus?.(`Memproses AI Siluet Jeda #${seenTimes.length} (YOLO26-S Seg ONNX)...`);
      const m = await segmentPlayersInFrameOnnx(opts.inputPath, t);
      if (m) masks.push(m);
    }
  }

  return {
    maskCount: masks.length,
    getMaskAtTime(t: number): PlayerSilhouetteMask | null {
      if (masks.length === 0) return null;
      let best = masks[0];
      let minD = Math.abs(best.time - t);
      for (const m of masks) {
        const d = Math.abs(m.time - t);
        if (d < minD) {
          minD = d;
          best = m;
        }
      }
      return minD <= 0.45 ? best : null;
    },
  };
}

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

  if (Array.isArray(tag.freezeStops)) {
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

  // Ancient .futsal fallback: only infer a stop when freezeStops was never written AND freezeTimestamp exists.
  const pd = tag.pauseDuration ?? fallbackPauseDuration ?? 0;
  if (typeof tag.freezeTimestamp === 'number' && pd >= 0.2) {
    return [
      {
        id: 'legacy-freeze',
        time: Math.max(start, Math.min(end, tag.freezeTimestamp)),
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
  const overlayFps = opts.fps ?? (clipDur <= 15 ? 25 : 20);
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
    | 'startTime'
    | 'endTime'
    | 'drawings'
    | 'voiceoverTranscript'
    | 'subtitleCues'
    | 'burnSubtitle'
    | 'courtCalibrationPoints'
    | 'courtCalibrationFrames'
    | 'courtCalibrationAnchorTime'
  >;
  chromaConfig?: ChromaFloorConfig | null;
  getSilhouetteMaskAtTime?: (t: number) => PlayerSilhouetteMask | null;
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
            homographyResult: resolveClipHomographyAtTime(opts.tag, t),
            courtCalibrationFrames: opts.tag.courtCalibrationFrames ?? null,
            courtCalibrationAnchorTime: opts.tag.courtCalibrationAnchorTime ?? null,
            chromaConfig: opts.chromaConfig,
            silhouetteMask: opts.getSilhouetteMaskAtTime?.(t) ?? null,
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
