import type { Photo } from "../api";

/** The sharpest frame of one burst, and how sharp it is. */
export interface BurstBest {
  id: string;
  sharpness: number;
}

/**
 * Whether the quick pass's suggestion still stands for a photo. A photo
 * kept by hand is the person's decision, so a suggestion against it is
 * dropped everywhere: filters, marks on the sheet.
 */
export const suggestionStands = (photo: Photo) => photo.flag !== 1;

/** Sharpness that can win a burst: measured, not suggested for rejection and not rejected by hand. */
function contender(photo: Photo): number | null {
  if (!photo.score || photo.score.verdict === "reject" || photo.flag === -1) return null;
  return photo.score.sharpness;
}

/**
 * For each burst of two or more frames, the sharpest measured frame that
 * nobody (person or quick pass) has turned down. Keyed by burst index.
 */
export function sharpestInBursts(photos: Photo[]): Map<number, BurstBest> {
  const best = new Map<number, BurstBest>();
  for (const photo of photos) {
    if (photo.burstSize < 2) continue;
    const sharpness = contender(photo);
    if (sharpness === null) continue;
    const current = best.get(photo.burst);
    if (!current || sharpness > current.sharpness) best.set(photo.burst, { id: photo.id, sharpness });
  }
  return best;
}

/** How sharp a frame is next to its burst's sharpest, in whole percent; null when there is nothing to compare. */
export function shareOfBest(photo: Photo, best: BurstBest | undefined): number | null {
  if (!photo.score || !best || best.sharpness <= 0) return null;
  return Math.round((photo.score.sharpness / best.sharpness) * 100);
}
