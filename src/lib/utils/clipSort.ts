import type { PresentationSlide, VideoTagEvent } from '$lib/types';

export type ClipSortMode =
  | 'default'
  | 'time-asc'
  | 'time-desc'
  | 'category'
  | 'player'
  | 'label'
  | 'favorite'
  | 'match';

export const CLIP_SORT_OPTIONS: { id: ClipSortMode; label: string }[] = [
  { id: 'time-asc', label: 'Waktu Video (Awal → Akhir)' },
  { id: 'time-desc', label: 'Waktu Video (Akhir → Awal)' },
  { id: 'category', label: 'Kategori / Tag (A → Z)' },
  { id: 'player', label: 'Pemain (# / A → Z)' },
  { id: 'label', label: 'Label Taktis (A → Z)' },
  { id: 'favorite', label: 'Favorit / Prioritas Dulu' },
  { id: 'match', label: 'Pertandingan' },
];

const RATING_RANK: Record<string, number> = {
  '⭐⭐⭐ Bagus': 3,
  '⚠️ Evaluasi': 2,
  '❌ Kesalahan Fatal': 1,
};

export function parsePlayerSortKey(label?: string): [number, string] {
  const clean = (label || '').trim();
  if (!clean) return [999999, '\uffff'];
  const numMatch = clean.match(/^#?(\d+)/);
  if (numMatch) {
    return [parseInt(numMatch[1], 10), clean.toLowerCase()];
  }
  return [999998, clean.toLowerCase()];
}

export function compareTagForSort(
  a: { tag: VideoTagEvent; matchTitle?: string },
  b: { tag: VideoTagEvent; matchTitle?: string },
  mode: ClipSortMode
): number {
  if (mode === 'default') return 0;

  if (mode === 'time-asc') {
    return a.tag.startTime - b.tag.startTime || a.tag.title.localeCompare(b.tag.title, 'id');
  }

  if (mode === 'time-desc') {
    return b.tag.startTime - a.tag.startTime || a.tag.title.localeCompare(b.tag.title, 'id');
  }

  if (mode === 'category') {
    return (
      a.tag.category.localeCompare(b.tag.category, 'id') ||
      a.tag.startTime - b.tag.startTime
    );
  }

  if (mode === 'player') {
    const [aNum, aStr] = parsePlayerSortKey(a.tag.playerLabel);
    const [bNum, bStr] = parsePlayerSortKey(b.tag.playerLabel);
    if (aNum !== bNum) return aNum - bNum;
    return aStr.localeCompare(bStr, 'id') || a.tag.startTime - b.tag.startTime;
  }

  if (mode === 'label') {
    const aLbl = a.tag.labels?.[0]?.name || '\uffff';
    const bLbl = b.tag.labels?.[0]?.name || '\uffff';
    return (
      aLbl.localeCompare(bLbl, 'id') ||
      a.tag.category.localeCompare(b.tag.category, 'id') ||
      a.tag.startTime - b.tag.startTime
    );
  }

  if (mode === 'favorite') {
    const favDiff = Number(Boolean(b.tag.favorite)) - Number(Boolean(a.tag.favorite));
    if (favDiff !== 0) return favDiff;
    const rateDiff =
      (b.tag.rating ? (RATING_RANK[b.tag.rating] ?? 0) : 0) -
      (a.tag.rating ? (RATING_RANK[a.tag.rating] ?? 0) : 0);
    if (rateDiff !== 0) return rateDiff;
    return a.tag.startTime - b.tag.startTime;
  }

  if (mode === 'match') {
    return (
      (a.matchTitle || '').localeCompare(b.matchTitle || '', 'id') ||
      a.tag.startTime - b.tag.startTime
    );
  }

  return 0;
}

/**
 * Sort contiguous runs of clip slides while keeping manual divider slides (title/image/tactical) in place.
 */
export function sortPresentationSlides(
  slides: PresentationSlide[],
  mode: ClipSortMode
): PresentationSlide[] {
  if (mode === 'default' || slides.length < 2) return [...slides];

  const out: PresentationSlide[] = [];
  let clipRun: Extract<PresentationSlide, { kind: 'clip' }>[] = [];

  const flushRun = () => {
    if (clipRun.length === 0) return;
    clipRun.sort((a, b) => compareTagForSort(a, b, mode));
    out.push(...clipRun);
    clipRun = [];
  };

  for (const slide of slides) {
    if (slide.kind === 'clip') {
      clipRun.push(slide);
    } else {
      flushRun();
      out.push(slide);
    }
  }
  flushRun();
  return out;
}
