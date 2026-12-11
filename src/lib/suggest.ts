import type { Photo } from "../api";
import { burstsOf, keepFor, ranked } from "./burstReview";
import { rankBurst, rankKeys, worstLook, type Measure, type Sharp, type SharpLook } from "./rank";
import { suggestionStands } from "./sharpness";

/**
 * What the scorer proposes for each frame, as a tag the person can filter
 * by: the best of its burst, one of the others it would keep, or one it
 * would drop. The tags follow the same ranking and keep count as the burst
 * review, so filtering by a tag shows what confirming a burst would do.
 * A tag is only a proposal: nothing is marked until the person marks it.
 */
export type Pick = "best" | "second" | "drop";

export interface Suggestion {
  pick: Pick;
  /** 0 for the best frame of the burst. */
  rank: number;
  size: number;
  /** The looks the burst is ranked by; empty when the quick pass turned the frame down. */
  measures: Measure[];
  /** The frame's weighted mean of those looks, 0 to 1. */
  value: number | null;
  /** The camera's AF box missed the subject. */
  off: boolean;
  /** How sharp the frame is (`rank.howSharp`); null when unknown. */
  sharp: Sharp | null;
  /** The look that says so. */
  by: SharpLook | null;
}

/** A tag for every frame that has a measure; frames not measured yet have none. */
export function suggestions(photos: Photo[]): Map<string, Suggestion> {
  const result = new Map<string, Suggestion>();
  for (const burst of burstsOf(photos)) {
    const ranking = rankBurst(burst);
    const scores = rankKeys(ranking);
    const keep = keepFor(burst);
    ranked(burst, scores).forEach((photo, rank) => {
      if ((scores.get(photo.id) ?? -1) < 0) return;
      const size = burst.length;
      const value = ranking.value.get(photo.id) ?? null;
      const off = ranking.off.has(photo.id);
      const worst = worstLook(photo);
      const [sharp, by] = [worst?.sharp ?? null, worst?.look ?? null];
      if (photo.score?.verdict === "reject") {
        result.set(photo.id, { pick: "drop", rank, size, measures: [], value, off, sharp, by });
        return;
      }
      const pick: Pick = rank >= keep ? "drop" : rank === 0 ? "best" : "second";
      result.set(photo.id, { pick, rank, size, measures: ranking.measures, value, off, sharp, by });
    });
  }
  return result;
}

/**
 * Whether a photo carries a tag as it is now. A frame kept by hand is the
 * person's decision, so it no longer counts as one to drop.
 */
export function pickOf(photo: Photo, picks: Map<string, Suggestion>): Pick | null {
  const suggestion = picks.get(photo.id);
  if (!suggestion) return null;
  if (suggestion.pick === "drop" && !suggestionStands(photo)) return null;
  return suggestion.pick;
}

/** A frame tagged to drop because it is blurred where the camera focused. */
export function blurredDrop(photo: Photo, picks: Map<string, Suggestion>): boolean {
  return pickOf(photo, picks) === "drop" && picks.get(photo.id)?.sharp === "blurred";
}

/**
 * A frame tagged to keep that is not surely sharp: soft, or one the judge
 * cannot tell. The ones worth a look before trusting the tag.
 */
export function unsureKeep(photo: Photo, picks: Map<string, Suggestion>): boolean {
  const pick = pickOf(photo, picks);
  return (pick === "best" || pick === "second") && picks.get(photo.id)?.sharp === "soft";
}

export type PickCounts = Record<Pick | "blurred" | "unsure", number>;

export function pickCounts(photos: Photo[], picks: Map<string, Suggestion>): PickCounts {
  const counts: PickCounts = { best: 0, second: 0, drop: 0, blurred: 0, unsure: 0 };
  for (const photo of photos) {
    const pick = pickOf(photo, picks);
    if (pick) counts[pick] += 1;
    if (blurredDrop(photo, picks)) counts.blurred += 1;
    if (unsureKeep(photo, picks)) counts.unsure += 1;
  }
  return counts;
}
