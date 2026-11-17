import type { Photo } from "../api";
import type { ColorLabel } from "./marks";

export type FlagFilter = "all" | "unflagged" | "kept" | "rejected";
export type ShutterFilter = "all" | "fast" | "mid" | "slow";
export type IsoFilter = "all" | "low" | "mid" | "high";

export interface Filters {
  flag: FlagFilter;
  /** Minimum stars, 0 = any. */
  minRating: number;
  color: ColorLabel | null;
  camera: string | null;
  lens: string | null;
  shutter: ShutterFilter;
  iso: IsoFilter;
  /** Show one frame per burst. */
  stack: boolean;
}

export const defaultFilters: Filters = {
  flag: "all",
  minRating: 0,
  color: null,
  camera: null,
  lens: null,
  shutter: "all",
  iso: "all",
  stack: false
};

/** Faster than 1/1000 freezes; slower than 1/250 is a panning shot. */
export function shutterBucket(seconds: number | null): ShutterFilter | null {
  if (seconds === null || seconds <= 0) return null;
  if (seconds < 1 / 1000 + 1e-9) return "fast";
  if (seconds <= 1 / 250 + 1e-9) return "mid";
  return "slow";
}

export function isoBucket(iso: number | null): IsoFilter | null {
  if (!iso) return null;
  if (iso <= 400) return "low";
  if (iso <= 1600) return "mid";
  return "high";
}

export function matches(photo: Photo, filters: Filters): boolean {
  if (filters.flag === "unflagged" && photo.flag !== 0) return false;
  if (filters.flag === "kept" && photo.flag !== 1) return false;
  if (filters.flag === "rejected" && photo.flag !== -1) return false;
  if (photo.rating < filters.minRating) return false;
  if (filters.color && photo.color !== filters.color) return false;
  if (filters.camera && photo.camera !== filters.camera) return false;
  if (filters.lens && photo.lens !== filters.lens) return false;
  if (filters.shutter !== "all" && shutterBucket(photo.exposureTime) !== filters.shutter) return false;
  if (filters.iso !== "all" && isoBucket(photo.iso) !== filters.iso) return false;
  return true;
}

export const isFiltering = (filters: Filters) =>
  filters.flag !== "all" ||
  filters.minRating > 0 ||
  filters.color !== null ||
  filters.camera !== null ||
  filters.lens !== null ||
  filters.shutter !== "all" ||
  filters.iso !== "all";

/** A photo as shown: its frame number in the shoot and, when stacked, how many frames it stands for. */
export interface VisibleItem {
  photo: Photo;
  frame: number;
  stack: number;
}

/** The frame that represents a burst: a kept one, else the best rated, else the first not rejected. */
function stackCover(members: Array<{ photo: Photo; frame: number }>) {
  let best = members[0];
  const score = (photo: Photo) => (photo.flag === 1 ? 100 : 0) + photo.rating * 10 + (photo.flag === -1 ? -1000 : 0);
  for (const member of members) if (score(member.photo) > score(best.photo)) best = member;
  return best;
}

export function visibleItems(photos: Photo[], filters: Filters): VisibleItem[] {
  const shown = photos.map((photo, frame) => ({ photo, frame })).filter(({ photo }) => matches(photo, filters));
  if (!filters.stack) return shown.map((item) => ({ ...item, stack: 0 }));
  const items: VisibleItem[] = [];
  let group: Array<{ photo: Photo; frame: number }> = [];
  const flush = () => {
    if (!group.length) return;
    const cover = stackCover(group);
    items.push({ ...cover, stack: group.length });
    group = [];
  };
  for (const item of shown) {
    if (group.length && group[0].photo.burst !== item.photo.burst) flush();
    group.push(item);
  }
  flush();
  return items;
}

export interface FlagCounts {
  all: number;
  unflagged: number;
  kept: number;
  rejected: number;
}

export function flagCounts(photos: Photo[]): FlagCounts {
  const counts = { all: photos.length, unflagged: 0, kept: 0, rejected: 0 };
  for (const photo of photos) {
    if (photo.flag === 1) counts.kept += 1;
    else if (photo.flag === -1) counts.rejected += 1;
    else counts.unflagged += 1;
  }
  return counts;
}

/** Distinct non-empty values, most common first. */
export function distinct(photos: Photo[], key: "camera" | "lens"): string[] {
  const counts = new Map<string, number>();
  for (const photo of photos) {
    const value = photo[key];
    if (value) counts.set(value, (counts.get(value) ?? 0) + 1);
  }
  return [...counts.entries()].sort((a, b) => b[1] - a[1]).map(([value]) => value);
}
