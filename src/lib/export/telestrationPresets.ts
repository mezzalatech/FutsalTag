import type { BroadcastAnimationStyle, TelestrationStylePreset } from '$lib/types';

export const TELESTRATION_PRESETS_STORAGE_KEY = 'futsaltag_telestration_presets_v1';

export const BUILTIN_TELESTRATION_PRESETS: TelestrationStylePreset[] = [
  {
    id: 'broadcast-pro-cyan',
    label: 'Broadcast Pro Cyan',
    builtIn: true,
    color: '#00F0FF',
    sizeScale: 1.0,
    pauseDuration: 3.0,
    isFloorBlend: true,
    animationStyle: 'draw-on',
    motionTrail: false,
    puddleEffect: true,
  },
  {
    id: 'taktik-kontras-kuning',
    label: 'Taktik Kontras Kuning',
    builtIn: true,
    color: '#FACC15',
    sizeScale: 1.1,
    pauseDuration: 3.5,
    isFloorBlend: true,
    animationStyle: 'draw-on',
    motionTrail: true,
    puddleEffect: false,
  },
  {
    id: 'cepat-bersih-putih',
    label: 'Cepat Bersih Putih',
    builtIn: true,
    color: '#FFFFFF',
    sizeScale: 0.95,
    pauseDuration: 2.0,
    isFloorBlend: false,
    animationStyle: 'none',
    motionTrail: false,
    puddleEffect: false,
  },
];

const VALID_ANIMATIONS: BroadcastAnimationStyle[] = ['none', 'fade', 'draw-on', 'pulse'];

function clamp(val: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, val));
}

export function normalizeTelestrationPreset(raw: unknown): TelestrationStylePreset | null {
  if (!raw || typeof raw !== 'object') return null;
  const r = raw as Record<string, unknown>;
  const id = typeof r.id === 'string' ? r.id.trim() : '';
  const label = typeof r.label === 'string' ? r.label.trim().slice(0, 32) : '';
  if (!id || !label) return null;
  const rawColor = typeof r.color === 'string' ? r.color.trim() : '';
  const color = /^#[0-9a-fA-F]{6}$/.test(rawColor) ? rawColor.toUpperCase() : '#00F0FF';
  const rawScale = typeof r.sizeScale === 'number' && Number.isFinite(r.sizeScale) ? r.sizeScale : 1.0;
  const rawPause = typeof r.pauseDuration === 'number' && Number.isFinite(r.pauseDuration) ? r.pauseDuration : 3.0;
  const anim = VALID_ANIMATIONS.includes(r.animationStyle as BroadcastAnimationStyle)
    ? (r.animationStyle as BroadcastAnimationStyle)
    : 'none';
  return {
    id,
    label,
    builtIn: false,
    color,
    sizeScale: Number(clamp(rawScale, 0.4, 2.5).toFixed(2)),
    pauseDuration: Number(clamp(rawPause, 0.5, 10.0).toFixed(1)),
    isFloorBlend: Boolean(r.isFloorBlend),
    animationStyle: anim,
    motionTrail: Boolean(r.motionTrail),
    puddleEffect: Boolean(r.puddleEffect),
  };
}

export function loadCustomTelestrationPresets(): TelestrationStylePreset[] {
  if (typeof localStorage === 'undefined') return [];
  try {
    const raw = localStorage.getItem(TELESTRATION_PRESETS_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed
      .map(normalizeTelestrationPreset)
      .filter((p): p is TelestrationStylePreset => p !== null);
  } catch {
    return [];
  }
}

export function saveCustomTelestrationPresets(presets: TelestrationStylePreset[]): void {
  if (typeof localStorage === 'undefined') return;
  try {
    localStorage.setItem(TELESTRATION_PRESETS_STORAGE_KEY, JSON.stringify(presets));
  } catch {
    // Ignore storage quota errors
  }
}

export function upsertCustomTelestrationPreset(
  list: TelestrationStylePreset[],
  rawName: string,
  values: Omit<TelestrationStylePreset, 'id' | 'label' | 'builtIn'>
): { list: TelestrationStylePreset[]; saved: TelestrationStylePreset } | null {
  const label = rawName.trim().slice(0, 32);
  if (!label) return null;
  const existing = list.find((p) => p.label.toLowerCase() === label.toLowerCase());
  const normalized = normalizeTelestrationPreset({
    ...values,
    id: existing?.id ?? `tsp-${Date.now()}`,
    label,
  });
  if (!normalized) return null;
  const next = existing
    ? list.map((p) => (p.id === existing.id ? normalized : p))
    : [...list, normalized];
  return { list: next, saved: normalized };
}
