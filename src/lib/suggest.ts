import type { Photo } from "../api";
import { basisOf, burstsOf, burstScores, defaultKeep, ranked, type Basis } from "./burstReview";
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
  /** What the burst is ranked by, or `quick` when the quick pass turned the frame down. */
  basis: Basis | "quick";
}

/** A tag for every frame that has a measure; frames not measured yet have none. */
export function suggestions(photos: Photo[]): Map<string, Suggestion> {
  const result = new Map<string, Suggestion>();
  for (const burst of burstsOf(photos)) {
    const scores = burstScores(burst);
    const basis = basisOf(burst);
    const keep = defaultKeep(burst.length);
    ranked(burst, scores).forEach((photo, rank) => {
      // A frame the camera found no focus for still gets a tag (it ranks last); an unmeasured one does not.
      const measured = (scores.get(photo.id) ?? -1) >= 0 || (basis === "focus" && photo.score);
      if (!measured) return;
      const size = burst.length;
      if (photo.score?.verdict === "reject") {
        result.set(photo.id, { pick: "drop", rank, size, basis: "quick" });
        return;
      }
      const pick: Pick = rank === 0 ? "best" : rank < keep ? "second" : "drop";
      result.set(photo.id, { pick, rank, size, basis });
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

export type PickCounts = Record<Pick, number>;

export function pickCounts(photos: Photo[], picks: Map<string, Suggestion>): PickCounts {
  const counts: PickCounts = { best: 0, second: 0, drop: 0 };
  for (const photo of photos) {
    const pick = pickOf(photo, picks);
    if (pick) counts[pick] += 1;
  }
  return counts;
}
