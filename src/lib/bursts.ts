import type { Photo } from "../api";

/** Same rule as `crates/core/src/bursts.rs`; used by the browser demo only. */
export const BURST_GAP_SECONDS = 1.0;

export function captureSeconds(text: string | null): number | null {
  if (!text) return null;
  const match = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(\.\d+)?/.exec(text);
  if (!match) return null;
  const [, year, month, day, hour, minute, second, fraction] = match;
  const base = Date.UTC(+year, +month - 1, +day, +hour, +minute, +second) / 1000;
  return base + (fraction ? Number(`0${fraction}`) : 0);
}

export function assignBursts(photos: Photo[]): Photo[] {
  const result: Photo[] = [];
  let group = -1;
  let start = 0;
  const sizes: number[] = [];
  photos.forEach((photo, index) => {
    const previous = photos[index - 1];
    const gap =
      previous && captureSeconds(photo.capturedAt) !== null && captureSeconds(previous.capturedAt) !== null
        ? captureSeconds(photo.capturedAt)! - captureSeconds(previous.capturedAt)!
        : null;
    const joined = gap !== null && gap >= 0 && gap <= BURST_GAP_SECONDS && previous.camera === photo.camera;
    if (!joined) {
      if (group >= 0) sizes.push(index - start);
      group += 1;
      start = index;
    }
    result.push({ ...photo, burst: group, burstSize: 0 });
  });
  if (photos.length) sizes.push(photos.length - start);
  return result.map((photo) => ({ ...photo, burstSize: sizes[photo.burst] }));
}
