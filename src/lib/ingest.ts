import type { CopyProgress, Photo } from "../api";

const PHOTO_ROOT_KEY = "framescout-photo-root";

/** Where card imports go, as last chosen. */
export function storedPhotoRoot(): string | null {
  try {
    return localStorage.getItem(PHOTO_ROOT_KEY);
  } catch {
    return null;
  }
}

export function storePhotoRoot(root: string) {
  try {
    localStorage.setItem(PHOTO_ROOT_KEY, root);
  } catch {
    // Storage may be unavailable; the choice still holds for this session.
  }
}

const pad = (value: number) => String(value).padStart(2, "0");

/**
 * The date in a card import's folder name: the day of the card's first
 * photo, or today (local time) when the photo carries no date.
 */
export function shootDate(firstCaptured: string | null, now: Date): string {
  if (firstCaptured && /^\d{4}-\d{2}-\d{2}/.test(firstCaptured)) return firstCaptured.slice(0, 10);
  return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
}

/**
 * The shoot as it is after more photos have landed: the new list's photos in
 * its order, each keeping the marks it has here (marks made during the copy
 * may still be on their way to the library).
 */
export function mergeArrivals(shown: Photo[], fresh: Photo[]): Photo[] {
  const local = new Map(shown.map((photo) => [photo.id, photo]));
  return fresh.map((photo) => {
    const known = local.get(photo.id);
    return known ? { ...photo, flag: known.flag, rating: known.rating, color: known.color } : photo;
  });
}

/** How far a copy has got, by bytes (photos vary in size; the bar should not jump). */
export function copiedShare(progress: CopyProgress | null): number {
  if (!progress || progress.bytes === 0) return progress && progress.photos > 0 ? progress.photosDone / progress.photos : 0;
  return Math.min(1, progress.bytesDone / progress.bytes);
}
