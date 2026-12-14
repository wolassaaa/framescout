import type { Photo } from "../api";
import type { ColorLabel } from "./marks";
import { sharpLooks, WEAK_SUBJECT, worstLook } from "./rank";
import { suggestionStands } from "./sharpness";
import { blurredDrop, pickOf, suggestions, topFrames, unsureKeep, type Pick, type Suggestion } from "./suggest";

export type FlagFilter = "all" | "unflagged" | "kept" | "rejected";
export type ShutterFilter = "all" | "fast" | "mid" | "slow";
export type IsoFilter = "all" | "low" | "mid" | "high";
/** What the quick sharpness pass suggests: hide the frames it would reject, or show only those it questions. */
/** The scorer's tag: the best of each burst, the others it would keep, the ones it would drop. */
/**
 * A tag; "blurred": the frames tagged to drop for being blurred; or
 * "unsure": the frames tagged to keep that are not surely sharp.
 */
export type PickFilter = "all" | Pick | "blurred" | "unsure";
export type QualityFilter = "all" | "hide-reject" | "review" | "reject";
/** Capture order, or by how sharp each frame reads, least or most sharp first. */
export type Order = "time" | "soft-first" | "sharp-first";

export interface Filters {
  flag: FlagFilter;
  /** Minimum stars, 0 = any. */
  minRating: number;
  color: ColorLabel | null;
  camera: string | null;
  lens: string | null;
  shutter: ShutterFilter;
  iso: IsoFilter;
  quality: QualityFilter;
  pick: PickFilter;
  /** A photo of the collection to show (cars that look alike); null for every photo. */
  collection: string | null;
  /**
   * Show only this many of the best frames among what the other filters
   * show (`suggest.topFrames`); null for all of them.
   */
  top: number | null;
  order: Order;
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
  quality: "all",
  pick: "all",
  collection: null,
  top: null,
  order: "time",
  stack: false
};

/**
 * What a shoot opens with: each burst stacked behind one frame, so a pass
 * of fifty frames is one cell and not six rows of near-twins.
 */
export const openingFilters: Filters = { ...defaultFilters, stack: true };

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

/** Photos kept by hand never count as questioned: the person has decided. */
function matchesQuality(photo: Photo, quality: QualityFilter): boolean {
  if (quality === "all") return true;
  const verdict = suggestionStands(photo) ? photo.score?.verdict : undefined;
  if (quality === "hide-reject") return verdict !== "reject";
  if (quality === "review") return verdict === "review" || verdict === "reject";
  return verdict === "reject";
}

/** `within`: the photos of the collection `filters.collection` names, when there is one. */
export function matches(
  photo: Photo,
  filters: Filters,
  picks: Map<string, Suggestion> = new Map(),
  within: ReadonlySet<string> | null = null
): boolean {
  if (within && !within.has(photo.id)) return false;
  if (filters.flag === "unflagged" && photo.flag !== 0) return false;
  if (filters.flag === "kept" && photo.flag !== 1) return false;
  if (filters.flag === "rejected" && photo.flag !== -1) return false;
  if (photo.rating < filters.minRating) return false;
  if (filters.color && photo.color !== filters.color) return false;
  if (filters.camera && photo.camera !== filters.camera) return false;
  if (filters.lens && photo.lens !== filters.lens) return false;
  if (filters.shutter !== "all" && shutterBucket(photo.exposureTime) !== filters.shutter) return false;
  if (filters.iso !== "all" && isoBucket(photo.iso) !== filters.iso) return false;
  if (!matchesQuality(photo, filters.quality)) return false;
  if (filters.pick === "blurred") {
    if (!blurredDrop(photo, picks)) return false;
  } else if (filters.pick === "unsure") {
    if (!unsureKeep(photo, picks)) return false;
  } else if (filters.pick !== "all" && pickOf(photo, picks) !== filters.pick) return false;
  return true;
}

/** The photos of the collection `photoId` is in; null when it is in none (or `photoId` is null). */
export function collectionOf(
  collections: ReadonlyArray<{ photos: string[] }>,
  photoId: string | null
): ReadonlySet<string> | null {
  if (!photoId) return null;
  const found = collections.find((collection) => collection.photos.includes(photoId));
  return found ? new Set(found.photos) : null;
}

export const isFiltering = (filters: Filters) =>
  filters.flag !== "all" ||
  filters.minRating > 0 ||
  filters.color !== null ||
  filters.camera !== null ||
  filters.lens !== null ||
  filters.shutter !== "all" ||
  filters.iso !== "all" ||
  filters.quality !== "all" ||
  filters.pick !== "all" ||
  filters.collection !== null ||
  filters.top !== null;

/**
 * The photos the filters show, each with its frame number in the shoot:
 * those every filter lets through, and of them the best `filters.top`.
 */
function passing(
  photos: Photo[],
  filters: Filters,
  picks: Map<string, Suggestion>,
  within: ReadonlySet<string> | null
): Array<{ photo: Photo; frame: number }> {
  const shown = photos
    .map((photo, frame) => ({ photo, frame }))
    .filter(({ photo }) => matches(photo, filters, picks, within));
  if (filters.top === null) return shown;
  const top = topFrames(
    shown.map(({ photo }) => photo),
    picks,
    filters.top
  );
  return shown.filter(({ photo }) => top.has(photo.id));
}

/** A photo as shown: its frame number in the shoot and, when stacked, how many frames it stands for. */
export interface VisibleItem {
  photo: Photo;
  frame: number;
  stack: number;
  /** A frame of the burst the person laid open: it has a cell of its own, whatever the stacking and the filters hide. */
  open: boolean;
}

/**
 * The frame that represents a burst: a kept one, else the best rated, else
 * one not rejected. Among equals the one the scorer ranks first wins (the
 * frame tagged best, when it is among them), then the sharpest frame the
 * quick pass does not turn down, then the first.
 */
function stackCover(members: Array<{ photo: Photo; frame: number }>, picks: Map<string, Suggestion>) {
  const decided = (photo: Photo) => (photo.flag === 1 ? 100 : 0) + photo.rating * 10 + (photo.flag === -1 ? -1000 : 0);
  const rank = (photo: Photo) => picks.get(photo.id)?.rank ?? Infinity;
  const sharp = (photo: Photo) =>
    photo.score && photo.score.verdict !== "reject" ? photo.score.sharpness : -1;
  let best = members[0];
  for (const member of members) {
    const byPerson = decided(member.photo) - decided(best.photo);
    const byRank = rank(best.photo) - rank(member.photo);
    const better = byRank > 0 || (!(byRank < 0) && sharp(member.photo) > sharp(best.photo));
    if (byPerson > 0 || (byPerson === 0 && better)) best = member;
  }
  return best;
}

/**
 * Where a frame sorts by sharpness, least sharp first; null when nothing
 * has measured it.
 *
 * First its tier, as the review ranks a burst (`rank.rankKeys`): blurred,
 * then a weak subject, then soft or doubtful, then sharp, by the worst its
 * looks read (`rank.howSharp`). A frame no look reads (no AF point, no car
 * for the judge, no detector yet) is placed by what the quick pass says of
 * its sharpness instead: nothing sharp (a reject, or a pan it spared) with
 * the blurred, soft or smeared with the soft. A frame it questions for the
 * exposure alone is not soft for that.
 *
 * Then a reading that holds across bursts, never a share of the burst's
 * best (the best of a burst of poor frames is not a good frame): where the
 * judge's chance on a car, else the worst edge measure, lies between that
 * look's own blurred and soft lines, so a car and a face read on one scale.
 * A frame only the quick pass has read goes by its sharpest part, on a
 * scale of its own, so in a tier those frames sort apart from the others.
 */
function sharpnessKey(photo: Photo): [tier: number, scale: number, reading: number] | null {
  const looks = sharpLooks(photo);
  const worst = worstLook(photo);
  if (!worst && !photo.score) return null;
  const reasons = photo.score?.reasons ?? [];
  const blurred = worst ? worst.sharp === "blurred" : photo.score?.verdict === "reject" || reasons.includes("blurry");
  const soft = worst ? worst.sharp === "soft" : reasons.includes("soft") || reasons.includes("smeared");
  const weak = !!photo.subject && photo.subject.score < WEAK_SUBJECT;
  const tier = blurred ? 0 : weak ? 1 : soft ? 2 : 3;
  if (!worst) return [tier, 0, photo.score!.sharpness];
  const read = looks.find((look) => look.look === "judge") ?? worst;
  return [tier, 1, (read.value - read.lines.blurred) / (read.lines.soft - read.lines.blurred)];
}

/**
 * Ordered by how sharp each frame reads (`sharpnessKey`). Not by the
 * sharpest part of the frame alone, which counts texture and is often the
 * background: a car the judge reads blurred sorts with the blurred ones
 * however busy the fence behind it. Unmeasured photos go last in either
 * order; equals stay in the order they were taken.
 */
function sortBySharpness(items: VisibleItem[], order: Order): VisibleItem[] {
  if (order === "time") return items;
  const keys = new Map(items.map((item) => [item.photo.id, sharpnessKey(item.photo)]));
  const direction = order === "soft-first" ? 1 : -1;
  return [...items].sort((a, b) => {
    const left = keys.get(a.photo.id);
    const right = keys.get(b.photo.id);
    if (!left || !right) {
      if (left !== right) return left ? -1 : 1;
      return a.frame - b.frame;
    }
    const by = left.findIndex((part, index) => part !== right[index]);
    return by >= 0 ? (left[by] - right[by]) * direction : a.frame - b.frame;
  });
}

/**
 * The cells of the grid. `opened` is the burst the person laid open: every
 * frame of it is shown in its place, one cell each, though bursts are
 * stacked and though a filter would hide some of them.
 */
export function visibleItems(
  photos: Photo[],
  filters: Filters,
  picks: Map<string, Suggestion> = suggestions(photos),
  within: ReadonlySet<string> | null = null,
  opened: number | null = null
): VisibleItem[] {
  let shown = passing(photos, filters, picks, within);
  if (opened !== null) {
    const passed = new Set(shown.map(({ photo }) => photo.id));
    shown = photos
      .map((photo, frame) => ({ photo, frame }))
      .filter(({ photo }) => photo.burst === opened || passed.has(photo.id));
  }
  const open = (photo: Photo) => photo.burst === opened;
  if (!filters.stack)
    return sortBySharpness(
      shown.map((item) => ({ ...item, stack: 0, open: open(item.photo) })),
      filters.order
    );
  const items: VisibleItem[] = [];
  let group: Array<{ photo: Photo; frame: number }> = [];
  const flush = () => {
    if (!group.length) return;
    const cover = stackCover(group, picks);
    items.push({ ...cover, stack: group.length, open: false });
    group = [];
  };
  for (const item of shown) {
    if (open(item.photo)) {
      flush();
      items.push({ ...item, stack: 0, open: true });
      continue;
    }
    if (group.length && group[0].photo.burst !== item.photo.burst) flush();
    group.push(item);
  }
  flush();
  return sortBySharpness(items, filters.order);
}

/**
 * Every frame the shown items stand for, in capture order: with bursts
 * stacked, the frames behind each cover too. What "select all" selects, so
 * marking a tag's frames in one go does not stop at the covers.
 */
export function framesShown(
  photos: Photo[],
  filters: Filters,
  picks: Map<string, Suggestion> = suggestions(photos),
  within: ReadonlySet<string> | null = null
): string[] {
  return passing(photos, filters, picks, within).map(({ photo }) => photo.id);
}

/**
 * The frames to compare `photo` with: those of its burst the filters show,
 * or, when that leaves fewer than two (only the best frames are shown, say),
 * the whole burst. In capture order.
 */
export function burstMates(
  photos: Photo[],
  photo: Photo,
  filters: Filters,
  picks: Map<string, Suggestion> = suggestions(photos),
  within: ReadonlySet<string> | null = null
): string[] {
  const burst = photos.filter((item) => item.burst === photo.burst);
  const shown = passing(photos, filters, picks, within)
    .filter((item) => item.photo.burst === photo.burst)
    .map((item) => item.photo);
  return (shown.length >= 2 ? shown : burst).map((item) => item.id);
}

/** A frame of a burst as the strip shows it. */
export interface StripFrame {
  photo: Photo;
  /** Its place in the shoot, from 0. */
  frame: number;
  /** Whether the grid has a cell of its own for it: not behind a stack's cover, not filtered out. */
  shown: boolean;
}

/**
 * The burst `photo` is in, every frame in the order it was taken, whatever
 * the filters hide: what came before and after it. Empty for a frame on its own.
 */
export function burstStrip(photos: Photo[], photo: Photo, items: VisibleItem[]): StripFrame[] {
  const shown = new Set(items.map((item) => item.photo.id));
  const strip: StripFrame[] = [];
  photos.forEach((item, frame) => {
    if (item.burst === photo.burst) strip.push({ photo: item, frame, shown: shown.has(item.id) });
  });
  return strip.length > 1 ? strip : [];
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

/** How far the quick pass has got, and what it suggests among the photos still undecided by hand. */
export interface QualityCounts {
  measured: number;
  review: number;
  reject: number;
}

export function qualityCounts(photos: Photo[]): QualityCounts {
  const counts = { measured: 0, review: 0, reject: 0 };
  for (const photo of photos) {
    if (!photo.score) continue;
    counts.measured += 1;
    if (!suggestionStands(photo)) continue;
    if (photo.score.verdict === "review") counts.review += 1;
    else if (photo.score.verdict === "reject") counts.reject += 1;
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
