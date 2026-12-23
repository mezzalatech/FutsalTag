import type {
  DrawingElement,
  VerticalFrameConfig,
  VerticalFrameSavedPreset,
  VerticalVideoFit,
} from '$lib/types';
import {
  getElementPointsAtTime,
  getInterpolatedPosition,
  isElementVisibleAtTime,
} from '$lib/tracking/playerTracker';

export const VERTICAL_FRAME_PRESETS: VerticalFrameSavedPreset[] = [
  {
    id: 'reels-pro-cyan',
    label: 'Reels Pro Cyan',
    builtIn: true,
    config: {
      mode: 'pro-card',
      videoFit: 'zoom',
      cropFocus: 'auto-ai',
      showCorners: true,
      showCourtLines: true,
      showFooter: true,
      bgColor: '#060D1F',
      accentColor: '#F8FAFC',
      secondaryColor: '#00E5FF',
      footerBgColor: '#040916',
    },
  },
  {
    id: 'tiktok-royal-gold',
    label: 'TikTok Royal Gold',
    builtIn: true,
    config: {
      mode: 'pro-card',
      videoFit: 'zoom',
      cropFocus: 'auto-ai',
      showCorners: true,
      showCourtLines: true,
      showFooter: true,
      bgColor: '#0A1736',
      accentColor: '#F5C45E',
      secondaryColor: '#CEA468',
      footerBgColor: '#060E22',
    },
  },
  {
    id: 'minimalis-evaluasi',
    label: 'Minimalis Evaluasi',
    builtIn: true,
    config: {
      mode: 'pro-card',
      videoFit: 'contain',
      cropFocus: 'center',
      showCorners: false,
      showCourtLines: false,
      showFooter: true,
      bgColor: '#F8FAFC',
      accentColor: '#0D1B3E',
      secondaryColor: '#1D4ED8',
      footerBgColor: '#0A1530',
    },
  },
];

const LOGICAL_W = 1080;
const LOGICAL_H = 1920;
const HEADER_H = 400;
const VIDEO_H = 1060;
const FOOTER_STRIP_H = 132;

export function formatVerticalClipTitle(rawTitle: string): string {
  const cleaned = (rawTitle || '')
    .replace(/\s*\(\d+:\d+(?:\.\d+)?\s*-\s*\d+:\d+(?:\.\d+)?\)\s*$/g, '')
    .trim();
  return cleaned || 'FUTSAL HIGHLIGHT';
}

export function computeVerticalVideoSlot(
  outWidth: number,
  outHeight: number
): { videoY: number; videoH: number } {
  const videoY = Math.round((HEADER_H / LOGICAL_H) * outHeight) & ~1;
  const maxH = Math.max(2, outHeight - videoY);
  const rawH = Math.round((VIDEO_H / LOGICAL_H) * outHeight) & ~1;
  const videoH = Math.max(2, Math.min(maxH, rawH));
  return { videoY, videoH };
}

export function loadImageSafe(src: string | null | undefined): Promise<HTMLImageElement | null> {
  if (!src || typeof Image === 'undefined') return Promise.resolve(null);
  return new Promise((resolve) => {
    let settled = false;
    const finish = (img: HTMLImageElement | null) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve(img);
    };
    const timer = setTimeout(() => finish(null), 2500);
    const img = new Image();
    img.crossOrigin = 'anonymous';
    img.onload = () => finish(img);
    img.onerror = () => finish(null);
    img.src = src;
  });
}

function hexToRgb(hex: string): { r: number; g: number; b: number } {
  const clean = (hex || '#000000').replace('#', '');
  const full = clean.length === 3 ? clean.split('').map((c) => c + c).join('') : clean;
  const n = parseInt(full, 16) || 0;
  return { r: (n >> 16) & 255, g: (n >> 8) & 255, b: n & 255 };
}

function contrastOn(hex: string): string {
  const { r, g, b } = hexToRgb(hex);
  const lum = (0.299 * r + 0.587 * g + 0.114 * b) / 255;
  return lum > 0.56 ? '#0D1B3E' : '#F8FAFC';
}

function drawCornerStripes(
  ctx: CanvasRenderingContext2D,
  cx: number,
  cy: number,
  size: number,
  primary: string,
  secondary: string,
  corner: 'tl' | 'tr' | 'bl' | 'br'
) {
  ctx.save();
  ctx.translate(cx, cy);
  if (corner === 'tr') ctx.scale(-1, 1);
  if (corner === 'bl') ctx.scale(1, -1);
  if (corner === 'br') ctx.scale(-1, -1);

  ctx.fillStyle = primary;
  ctx.beginPath();
  ctx.moveTo(0, 0);
  ctx.lineTo(size * 0.42, 0);
  ctx.lineTo(0, size * 0.42);
  ctx.closePath();
  ctx.fill();

  ctx.strokeStyle = primary;
  ctx.lineWidth = 10;
  ctx.beginPath();
  ctx.moveTo(size * 0.62, 0);
  ctx.lineTo(0, size * 0.62);
  ctx.stroke();

  ctx.strokeStyle = secondary;
  ctx.lineWidth = 6;
  ctx.beginPath();
  ctx.moveTo(size * 0.8, 0);
  ctx.lineTo(0, size * 0.8);
  ctx.stroke();
  ctx.restore();
}

function drawCourtWatermark(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  color: string
) {
  const { r, g, b } = hexToRgb(color);
  ctx.save();
  ctx.beginPath();
  ctx.rect(x, y, w, h);
  ctx.clip();
  ctx.strokeStyle = `rgba(${r},${g},${b},0.13)`;
  ctx.fillStyle = `rgba(${r},${g},${b},0.13)`;
  ctx.lineWidth = 5;

  ctx.strokeRect(x + 28, y + 18, w - 56, h - 36);
  ctx.beginPath();
  ctx.arc(x + w / 2, y + h - 18, 220, Math.PI, 0, false);
  ctx.stroke();
  ctx.beginPath();
  ctx.arc(x + w / 2, y + h - 18, 125, Math.PI, 0, false);
  ctx.stroke();
  ctx.beginPath();
  ctx.moveTo(x + w * 0.25, y + 18);
  ctx.lineTo(x + w * 0.25, y + h - 18);
  ctx.moveTo(x + w * 0.75, y + 18);
  ctx.lineTo(x + w * 0.75, y + h - 18);
  ctx.stroke();
  ctx.beginPath();
  ctx.arc(x + w / 2, y + h - 170, 9, 0, Math.PI * 2);
  ctx.fill();
  ctx.restore();
}

function drawDefaultCrest(
  ctx: CanvasRenderingContext2D,
  cx: number,
  cy: number,
  primary: string,
  secondary: string
) {
  ctx.save();
  ctx.translate(cx, cy);
  ctx.beginPath();
  ctx.moveTo(0, -68);
  ctx.lineTo(60, -34);
  ctx.lineTo(60, 26);
  ctx.lineTo(0, 68);
  ctx.lineTo(-60, 26);
  ctx.lineTo(-60, -34);
  ctx.closePath();
  ctx.fillStyle = primary;
  ctx.fill();
  ctx.lineWidth = 7;
  ctx.strokeStyle = secondary;
  ctx.stroke();

  ctx.strokeStyle = contrastOn(primary);
  ctx.lineWidth = 8;
  ctx.lineCap = 'round';
  ctx.beginPath();
  ctx.moveTo(-24, -18);
  ctx.lineTo(-2, 4);
  ctx.moveTo(-2, -18);
  ctx.lineTo(-24, 4);
  ctx.stroke();

  ctx.beginPath();
  ctx.arc(18, -7, 12, 0, Math.PI * 2);
  ctx.stroke();

  ctx.strokeStyle = secondary;
  ctx.lineWidth = 6;
  ctx.beginPath();
  ctx.moveTo(-22, 26);
  ctx.lineTo(22, 26);
  ctx.lineTo(10, 14);
  ctx.moveTo(22, 26);
  ctx.lineTo(10, 38);
  ctx.stroke();
  ctx.restore();
}

function drawIgIcon(ctx: CanvasRenderingContext2D, cx: number, cy: number, color: string) {
  ctx.save();
  ctx.strokeStyle = color;
  ctx.fillStyle = color;
  ctx.lineWidth = 3;
  ctx.beginPath();
  ctx.roundRect(cx - 12, cy - 12, 24, 24, 6.5);
  ctx.stroke();
  ctx.beginPath();
  ctx.arc(cx, cy, 5.8, 0, Math.PI * 2);
  ctx.stroke();
  ctx.beginPath();
  ctx.arc(cx + 6.8, cy - 6.8, 1.8, 0, Math.PI * 2);
  ctx.fill();
  ctx.restore();
}

function drawTikTokIcon(ctx: CanvasRenderingContext2D, cx: number, cy: number, color: string) {
  ctx.save();
  ctx.strokeStyle = color;
  ctx.fillStyle = color;
  ctx.lineWidth = 3.2;
  ctx.lineCap = 'round';
  ctx.beginPath();
  ctx.arc(cx - 3, cy + 6.5, 5.2, 0, Math.PI * 2);
  ctx.fill();
  ctx.beginPath();
  ctx.moveTo(cx + 1.5, cy + 6.5);
  ctx.lineTo(cx + 1.5, cy - 11.5);
  ctx.quadraticCurveTo(cx + 7, cy - 9, cx + 11.5, cy - 4.5);
  ctx.stroke();
  ctx.restore();
}

function wrapLines(
  ctx: CanvasRenderingContext2D,
  text: string,
  maxWidth: number,
  maxLines: number
): string[] {
  const words = (text || '').trim().toUpperCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return [''];
  const lines: string[] = [];
  let line = words[0];
  for (let i = 1; i < words.length; i++) {
    const test = `${line} ${words[i]}`;
    if (ctx.measureText(test).width <= maxWidth) {
      line = test;
    } else {
      lines.push(line);
      line = words[i];
      if (lines.length >= maxLines - 1) {
        if (i + 1 < words.length) {
          line = words.slice(i).join(' ');
        }
        break;
      }
    }
  }
  lines.push(line);
  return lines.slice(0, maxLines);
}

export function extractCropFocusTrack(opts: {
  drawings: DrawingElement[];
  startTime: number;
  endTime: number;
  freezeStops?: { time: number; duration: number }[];
}): { focusX: number; focusPoints: [number, number][] } {
  const drawings = opts.drawings || [];
  if (drawings.length === 0) return { focusX: 0.5, focusPoints: [] };

  const start = opts.startTime;
  const end = Math.max(start + 0.2, opts.endTime);
  const dur = end - start;
  const steps = Math.max(2, Math.min(14, Math.ceil(dur / 0.45) + 1));

  const isTracked = (el: DrawingElement) =>
    (el.keyframes?.length ?? 0) > 1 || Object.keys(el.pointTracks ?? {}).length > 0;

  const rawSamples: { t: number; x: number }[] = [];
  for (let i = 0; i < steps; i++) {
    const t = Math.min(end, start + (i / (steps - 1)) * dur);
    const visible = drawings.filter((d) => isElementVisibleAtTime(d, t));
    const trackedVis = visible.filter(isTracked);
    const pool = trackedVis.length > 0 ? trackedVis : visible;
    if (pool.length === 0) continue;

    let sumX = 0;
    let count = 0;
    for (const el of pool) {
      const pts = getElementPointsAtTime(el, t);
      if (pts.length > 0) {
        const avgElX = pts.reduce((acc, p) => acc + p.x, 0) / pts.length;
        if (Number.isFinite(avgElX)) {
          sumX += avgElX;
          count += 1;
        }
      } else if (el.keyframes && el.keyframes.length > 0) {
        const pos = getInterpolatedPosition(el.keyframes, t);
        if (pos && Number.isFinite(pos.x)) {
          sumX += pos.x;
          count += 1;
        }
      }
    }
    if (count > 0) {
      rawSamples.push({ t, x: Math.max(0.05, Math.min(0.95, sumX / count)) });
    }
  }

  if (rawSamples.length === 0) return { focusX: 0.5, focusPoints: [] };

  // Smooth raw samples with a 3-point weighted moving average [0.25, 0.5, 0.25]
  const smoothed = rawSamples.map((s, idx) => {
    const prev = rawSamples[Math.max(0, idx - 1)].x;
    const next = rawSamples[Math.min(rawSamples.length - 1, idx + 1)].x;
    return { t: s.t, x: Math.max(0.05, Math.min(0.95, prev * 0.25 + s.x * 0.5 + next * 0.25)) };
  });

  const sortedX = [...smoothed.map((s) => s.x)].sort((a, b) => a - b);
  const mid = Math.floor(sortedX.length / 2);
  const medianX =
    sortedX.length % 2 === 0 ? (sortedX[mid - 1] + sortedX[mid]) / 2 : sortedX[mid];
  const minX = sortedX[0];
  const maxX = sortedX[sortedX.length - 1];

  if (maxX - minX < 0.03) {
    return { focusX: Number(medianX.toFixed(4)), focusPoints: [[0, Number(medianX.toFixed(4))]] };
  }

  const stops = [...(opts.freezeStops || [])]
    .filter((st) => st.duration > 0.05 && st.time >= start && st.time <= end)
    .sort((a, b) => a.time - b.time);

  const mapTime = (srcT: number): number => {
    let shift = 0;
    for (const st of stops) {
      if (srcT > st.time) shift += st.duration;
    }
    return Math.max(0, srcT - start + shift);
  };

  const interpX = (srcT: number): number => {
    if (srcT <= smoothed[0].t) return smoothed[0].x;
    if (srcT >= smoothed[smoothed.length - 1].t) return smoothed[smoothed.length - 1].x;
    for (let i = 0; i < smoothed.length - 1; i++) {
      const a = smoothed[i];
      const b = smoothed[i + 1];
      if (srcT >= a.t && srcT <= b.t) {
        const span = Math.max(1e-4, b.t - a.t);
        const f = (srcT - a.t) / span;
        return a.x + (b.x - a.x) * f;
      }
    }
    return medianX;
  };

  const combined: [number, number][] = smoothed.map((s) => [
    Number(mapTime(s.t).toFixed(3)),
    Number(s.x.toFixed(4)),
  ]);

  for (const st of stops) {
    const tHoldStart = mapTime(st.time);
    const xHold = Number(interpX(st.time).toFixed(4));
    combined.push([Number(tHoldStart.toFixed(3)), xHold]);
    combined.push([Number((tHoldStart + st.duration).toFixed(3)), xHold]);
  }

  combined.sort((a, b) => a[0] - b[0]);
  const deduped: [number, number][] = [];
  for (const pt of combined) {
    const prev = deduped[deduped.length - 1];
    if (prev && Math.abs(pt[0] - prev[0]) < 0.02) {
      prev[1] = pt[1];
    } else {
      deduped.push(pt);
    }
  }

  // Cap at 20 points evenly to keep FFmpeg filter expression compact
  let finalPts = deduped;
  if (finalPts.length > 20) {
    const picked: [number, number][] = [];
    for (let i = 0; i < 20; i++) {
      const idx = Math.round((i / 19) * (finalPts.length - 1));
      picked.push(finalPts[idx]);
    }
    finalPts = picked;
  }

  return { focusX: Number(medianX.toFixed(4)), focusPoints: finalPts };
}

function drawSampleCourt(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  fit: VerticalVideoFit,
  cropFocus: VerticalFrameConfig['cropFocus'] = 'center'
) {
  ctx.save();
  ctx.beginPath();
  ctx.rect(x, y, w, h);
  ctx.clip();

  const drawCourtScene = (dx: number, dy: number, dw: number, dh: number) => {
    const g = ctx.createLinearGradient(dx, dy, dx, dy + dh);
    g.addColorStop(0, '#13223b');
    g.addColorStop(0.28, '#1e3a5f');
    g.addColorStop(0.30, '#0f6cd4');
    g.addColorStop(1, '#094ea3');
    ctx.fillStyle = g;
    ctx.fillRect(dx, dy, dw, dh);

    ctx.strokeStyle = 'rgba(255,255,255,0.8)';
    ctx.lineWidth = 4;
    ctx.beginPath();
    ctx.moveTo(dx, dy + dh * 0.31);
    ctx.lineTo(dx + dw, dy + dh * 0.31);
    ctx.stroke();

    ctx.beginPath();
    ctx.moveTo(dx + dw * 0.32, dy + dh * 0.31);
    ctx.lineTo(dx + dw * 0.24, dy + dh);
    ctx.stroke();

    ctx.beginPath();
    ctx.ellipse(dx + dw * 0.85, dy + dh * 0.56, dw * 0.16, dh * 0.28, -0.1, Math.PI * 0.5, Math.PI * 1.5);
    ctx.stroke();

    // Spotlight cue player
    const px = dx + dw * 0.52;
    const py = dy + dh * 0.64;
    ctx.strokeStyle = '#00f0ff';
    ctx.lineWidth = 5;
    ctx.beginPath();
    ctx.ellipse(px, py + 12, dw * 0.045, dh * 0.025, 0, 0, Math.PI * 2);
    ctx.stroke();
    ctx.fillStyle = '#facc15';
    ctx.beginPath();
    ctx.roundRect(px - dw * 0.018, py - dh * 0.12, dw * 0.036, dh * 0.08, 8);
    ctx.fill();
    ctx.fillStyle = '#0f172a';
    ctx.fillRect(px - dw * 0.016, py - dh * 0.045, dw * 0.032, dh * 0.038);
  };

  if (fit === 'zoom') {
    const scale = Math.max(w / 1920, h / 1080);
    const dw = 1920 * scale;
    const dh = 1080 * scale;
    const frac = cropFocus === 'left' ? 0 : cropFocus === 'right' ? 1 : 0.5;
    drawCourtScene(x - (dw - w) * frac, y + (h - dh) / 2, dw, dh);
  } else {
    ctx.fillStyle = '#0b3d7a';
    ctx.fillRect(x, y, w, h);
    const fgH = (w * 1080) / 1920;
    drawCourtScene(x, y + (h - fgH) / 2, w, fgH);
  }
  ctx.restore();
}

export function drawVerticalFrameCard(
  ctx: CanvasRenderingContext2D,
  width: number,
  height: number,
  config: VerticalFrameConfig,
  opts: {
    clipTitle: string;
    logoImg?: HTMLImageElement | null;
    includeSampleVideo?: boolean;
  }
): void {
  ctx.save();
  ctx.clearRect(0, 0, width, height);
  ctx.scale(width / LOGICAL_W, height / LOGICAL_H);

  if (config.mode === 'blur') {
    if (opts.includeSampleVideo) {
      drawSampleCourt(ctx, 0, 0, LOGICAL_W, LOGICAL_H, 'contain');
      ctx.fillStyle = 'rgba(2, 6, 23, 0.35)';
      ctx.fillRect(0, 0, LOGICAL_W, LOGICAL_H);
      const fgH = (LOGICAL_W * 1080) / 1920;
      drawSampleCourt(ctx, 0, (LOGICAL_H - fgH) / 2, LOGICAL_W, fgH, 'zoom');
    }
    ctx.restore();
    return;
  }

  const footerStripH = config.showFooter ? FOOTER_STRIP_H : 0;
  const titleY = HEADER_H + VIDEO_H;
  const titleH = LOGICAL_H - titleY - footerStripH;

  // Card background
  ctx.fillStyle = config.bgColor;
  ctx.fillRect(0, 0, LOGICAL_W, LOGICAL_H);

  // Header
  if (config.showCorners) {
    drawCornerStripes(ctx, 0, 0, 250, config.accentColor, config.secondaryColor, 'tl');
    drawCornerStripes(ctx, LOGICAL_W, HEADER_H, 230, config.accentColor, config.secondaryColor, 'br');
  }

  const brandLabel = (config.brandName || 'ARF FUTSALTAG').trim().toUpperCase();
  if (config.showLogo) {
    if (opts.logoImg) {
      const maxLogoW = 250;
      const maxLogoH = 165;
      const ratio = Math.min(maxLogoW / opts.logoImg.width, maxLogoH / opts.logoImg.height);
      const lw = opts.logoImg.width * ratio;
      const lh = opts.logoImg.height * ratio;
      ctx.drawImage(opts.logoImg, (LOGICAL_W - lw) / 2, 155 - lh / 2, lw, lh);
    } else {
      drawDefaultCrest(ctx, LOGICAL_W / 2, 152, config.accentColor, config.secondaryColor);
    }
    ctx.fillStyle = config.accentColor;
    ctx.font = '900 44px system-ui, -apple-system, sans-serif';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillText(brandLabel, LOGICAL_W / 2, 294);
  } else {
    ctx.fillStyle = config.accentColor;
    ctx.font = '900 58px system-ui, -apple-system, sans-serif';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillText(brandLabel, LOGICAL_W / 2, HEADER_H / 2);
  }

  // Video slot
  if (opts.includeSampleVideo) {
    drawSampleCourt(ctx, 0, HEADER_H, LOGICAL_W, VIDEO_H, config.videoFit, config.cropFocus);
  } else {
    ctx.fillStyle = '#090f1d';
    ctx.fillRect(0, HEADER_H, LOGICAL_W, VIDEO_H);
  }

  // Crisp accent divider bars positioned just outside the video overlay area
  ctx.fillStyle = config.accentColor;
  ctx.fillRect(0, HEADER_H - 6, LOGICAL_W, 6);
  ctx.fillRect(0, titleY, LOGICAL_W, 6);

  // Title zone
  if (config.showCourtLines) {
    drawCourtWatermark(ctx, 0, titleY, LOGICAL_W, titleH, config.accentColor);
  }
  if (config.showCorners) {
    drawCornerStripes(ctx, 0, titleY + titleH, 165, config.accentColor, config.secondaryColor, 'bl');
    drawCornerStripes(ctx, LOGICAL_W, titleY, 165, config.accentColor, config.secondaryColor, 'tr');
  }

  const displayTitle =
    config.titleMode === 'auto'
      ? formatVerticalClipTitle(opts.clipTitle)
      : (config.manualTitle.trim() || formatVerticalClipTitle(opts.clipTitle));
  const subtitle = config.subtitleText.trim();

  ctx.fillStyle = config.accentColor;
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  const fontSize = displayTitle.length > 28 ? 50 : 58;
  ctx.font = `900 ${fontSize}px system-ui, -apple-system, sans-serif`;
  const lines = wrapLines(ctx, displayTitle, LOGICAL_W - 180, 2);
  const lineStep = fontSize * 1.18;
  const totalTextH = lines.length * lineStep + (subtitle ? 50 : 0);
  let startTextY = titleY + titleH / 2 - totalTextH / 2 + lineStep / 2;

  for (const ln of lines) {
    ctx.fillText(ln, LOGICAL_W / 2, startTextY);
    startTextY += lineStep;
  }

  if (subtitle) {
    ctx.fillStyle = config.secondaryColor;
    ctx.font = '700 28px system-ui, -apple-system, sans-serif';
    ctx.fillText(subtitle.toUpperCase(), LOGICAL_W / 2, startTextY + 12);
  }

  // Footer social strip
  if (config.showFooter) {
    const fy = LOGICAL_H - footerStripH;
    ctx.fillStyle = config.footerBgColor;
    ctx.fillRect(0, fy, LOGICAL_W, footerStripH);

    const fg = contrastOn(config.footerBgColor);
    const { r, g, b } = hexToRgb(fg);
    const ig = config.instagramHandle.trim();
    const tt = config.tiktokHandle.trim();
    const hasSocial = Boolean(ig || tt);
    const brandY = hasSocial ? fy + 44 : fy + footerStripH / 2;

    ctx.fillStyle = fg;
    ctx.font = '700 22px system-ui, -apple-system, sans-serif';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    const brandSpaced = brandLabel.split('').join(' ');
    ctx.fillText(brandSpaced, LOGICAL_W / 2, brandY);

    const textW = ctx.measureText(brandSpaced).width;
    ctx.strokeStyle = `rgba(${r},${g},${b},0.38)`;
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.moveTo(64, brandY);
    ctx.lineTo(Math.max(64, LOGICAL_W / 2 - textW / 2 - 28), brandY);
    ctx.moveTo(Math.min(LOGICAL_W - 64, LOGICAL_W / 2 + textW / 2 + 28), brandY);
    ctx.lineTo(LOGICAL_W - 64, brandY);
    ctx.stroke();

    if (hasSocial) {
      const sy = fy + 90;
      ctx.fillStyle = fg;
      ctx.textAlign = 'left';
      ctx.textBaseline = 'middle';

      if (ig && tt && ig.toLowerCase() === tt.toLowerCase()) {
        ctx.font = '600 24px system-ui, -apple-system, sans-serif';
        const handleW = ctx.measureText(ig).width;
        const iconsW = 86;
        let x = LOGICAL_W / 2 - (iconsW + handleW) / 2;
        drawIgIcon(ctx, x + 14, sy, fg);
        ctx.strokeStyle = `rgba(${r},${g},${b},0.45)`;
        ctx.lineWidth = 2;
        ctx.beginPath();
        ctx.moveTo(x + 36, sy - 11);
        ctx.lineTo(x + 36, sy + 11);
        ctx.stroke();
        drawTikTokIcon(ctx, x + 58, sy, fg);
        ctx.fillText(ig, x + iconsW, sy + 1);
      } else if (ig && tt) {
        let fontPx = 23;
        ctx.font = `600 ${fontPx}px system-ui, -apple-system, sans-serif`;
        const sepW = 54;
        const iconW = 34;
        let totalW = iconW + ctx.measureText(ig).width + sepW + iconW + ctx.measureText(tt).width;
        if (totalW > LOGICAL_W - 120) {
          fontPx = 19;
          ctx.font = `600 ${fontPx}px system-ui, -apple-system, sans-serif`;
          totalW = iconW + ctx.measureText(ig).width + sepW + iconW + ctx.measureText(tt).width;
        }
        let x = LOGICAL_W / 2 - totalW / 2;
        drawIgIcon(ctx, x + 12, sy, fg);
        x += iconW;
        ctx.fillText(ig, x, sy + 1);
        x += ctx.measureText(ig).width + sepW / 2;
        ctx.fillStyle = `rgba(${r},${g},${b},0.5)`;
        ctx.textAlign = 'center';
        ctx.fillText('·', x, sy);
        x += sepW / 2;
        ctx.fillStyle = fg;
        ctx.textAlign = 'left';
        drawTikTokIcon(ctx, x + 12, sy, fg);
        x += iconW;
        ctx.fillText(tt, x, sy + 1);
      } else if (ig) {
        ctx.font = '600 24px system-ui, -apple-system, sans-serif';
        const hw = ctx.measureText(ig).width;
        const x = LOGICAL_W / 2 - (36 + hw) / 2;
        drawIgIcon(ctx, x + 12, sy, fg);
        ctx.fillText(ig, x + 36, sy + 1);
      } else if (tt) {
        ctx.font = '600 24px system-ui, -apple-system, sans-serif';
        const hw = ctx.measureText(tt).width;
        const x = LOGICAL_W / 2 - (36 + hw) / 2;
        drawTikTokIcon(ctx, x + 12, sy, fg);
        ctx.fillText(tt, x + 36, sy + 1);
      }
    }
  }

  ctx.restore();
}

export async function renderVerticalFrameCardDataUrl(opts: {
  width: number;
  height: number;
  config: VerticalFrameConfig;
  clipTitle: string;
  fallbackClubLogoDataUrl?: string | null;
  drawings?: DrawingElement[];
  startTime?: number;
  endTime?: number;
  freezeStops?: { time: number; duration: number }[];
}): Promise<{
  framePngBase64: string;
  videoY: number;
  videoH: number;
  videoFit: VerticalVideoFit;
  focusX: number;
  focusPoints: [number, number][];
}> {
  const logoSrc = opts.config.showLogo
    ? opts.config.customLogoDataUrl || opts.fallbackClubLogoDataUrl || null
    : null;
  const logoImg = await loadImageSafe(logoSrc);
  const canvas = document.createElement('canvas');
  canvas.width = opts.width;
  canvas.height = opts.height;
  const ctx = canvas.getContext('2d');
  if (!ctx) {
    throw new Error('Gagal membuat canvas bingkai 9:16.');
  }
  drawVerticalFrameCard(ctx, opts.width, opts.height, opts.config, {
    clipTitle: opts.clipTitle,
    logoImg,
    includeSampleVideo: false,
  });
  const { videoY, videoH } = computeVerticalVideoSlot(opts.width, opts.height);

  let focusX = 0.5;
  let focusPoints: [number, number][] = [];
  if (opts.config.videoFit === 'zoom') {
    if (opts.config.cropFocus === 'left') {
      focusX = 0.0;
    } else if (opts.config.cropFocus === 'right') {
      focusX = 1.0;
    } else if (opts.config.cropFocus === 'auto-ai') {
      const track = extractCropFocusTrack({
        drawings: opts.drawings || [],
        startTime: opts.startTime ?? 0,
        endTime: opts.endTime ?? 1,
        freezeStops: opts.freezeStops,
      });
      focusX = track.focusX;
      focusPoints = track.focusPoints;
    }
  }

  return {
    framePngBase64: canvas.toDataURL('image/png'),
    videoY,
    videoH,
    videoFit: opts.config.videoFit,
    focusX,
    focusPoints,
  };
}
