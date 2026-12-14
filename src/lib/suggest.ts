import type { Photo } from "../api";
import { burstsOf, keepFor, ranked } from "./burstReview";
import { rankBurst, rankKeys, worstLook, type Measure, type Sharp, type SharpLook } from "./rank";
import { suggestionStands } from "./sharpness";
import { GOOD_SCORE } from "./triage";

/**
 * What the scorer proposes for each frame, as a tag the person can filter
 * by: the best of its burst, one of the others it would keep, a spare, or
 * one it would drop. The tags follow the same ranking and keep count as the
 * burst review: confirming a burst keeps its best and second frames and
 * rejects the spares with the ones to drop.
 *
 * A spare is past the keep line and nothing is wrong with it: it is sharp
 * on every look and its subject is a good one (`spare`). It is a twin of
 * what the burst keeps, so it is not shown as a frame the scorer turned
 * down, and the person decides apart from those whether twins go.
 * A tag is only a proposal: nothing is marked until the person marks it.
 */
export type Pick = "best" | "second" | "spare" | "drop";

const SUBJECTS = new Set(["car", "people"]);

/** A good picture in its own right: sharp on every look, of a car or people the detector scores well. */
function spare(photo: Photo, sharp: Sharp | null): boolean {
  const subject = photo.subject;
  return sharp === "sharp" && !!subject && SUBJECTS.has(subject.category) && subject.score >= GOOD_SCORE;
}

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
      const pick: Pick = rank >= keep ? (spare(photo, sharp) ? "spare" : "drop") : rank === 0 ? "best" : "second";
      result.set(photo.id, { pick, rank, size, measures: ranking.measures, value, off, sharp, by });
    });
  }
  return result;
}

/**
 * Whether a photo carries a tag as it is now. A frame kept by hand is the
 * person's decision, so it no longer counts as a spare or as one to drop.
 */
export function pickOf(photo: Photo, picks: Map<string, Suggestion>): Pick | null {
  const suggestion = picks.get(photo.id);
  if (!suggestion) return null;
  if ((suggestion.pick === "drop" || suggestion.pick === "spare") && !suggestionStands(photo)) return null;
  return suggestion.pick;
}

/**
 * Whether the frame is the one its burst (of two or more) ranks first, as
 * the review and the grid's best tag have it. Never a blurred frame: a
 * burst blurred throughout has no best (`keepFor` 0, every frame dropped),
 * and the frame the ranking puts first is one the judge, the car's edges
 * and the AF points read best, not the one with the most texture.
 */
export function bestOfBurst(suggestion: Suggestion | undefined): boolean {
  return !!suggestion && suggestion.size > 1 && suggestion.pick === "best" && suggestion.sharp !== "blurred";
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

/** The tags a frame among the best of a shoot can carry, the ones taken first. */
const TOP_ORDER: Pick[] = ["best", "second", "spare"];

/**
 * How good a frame is next to another of its kind, 0 to 2: 1 for being
 * sharp on every look, then half for how far its worst look reads above the
 * blurred line (a half of that at the soft line, and never quite all of it,
 * so two sharp frames do not tie) and half for the detector's score.
 * Not for comparing a car with a person: their looks read on other scales.
 * A car neither the judge nor its body edges have a reading for (too small)
 * gets the score alone: its AF points may be sharp on the fence beside it.
 * A first cut, set by reasoning and not on labels: the person's stars are
 * what it should be tuned on.
 */
export function standing(photo: Photo): number {
  const subject = photo.subject;
  const unseen = subject?.category === "car" && subject.sharp == null && subject.edge == null;
  const worst = unseen ? null : worstLook(photo);
  const sure = worst?.sharp === "sharp" ? 1 : 0;
  const span = worst ? worst.lines.soft - worst.lines.blurred : 0;
  const above = worst && span > 0 ? Math.max(0, (worst.value - worst.lines.blurred) / span) : 0;
  return sure + above / (1 + above) / 2 + (photo.subject?.score ?? 0) / 200;
}

/**
 * The `count` best frames of `photos`, best first: the frames tagged best,
 * then the second ones, then the spares, so every burst gives its best
 * before any gives a twin. Within a tag, frames with a subject (a car or
 * people) come before views and crowds, and each kind is ranked among its
 * own (`standing`): the best tenth of the cars stands with the best tenth
 * of the people, so the frames taken are of each kind as the shoot is.
 * Never a frame tagged to drop or rejected by hand; fewer than `count`
 * when there are not that many.
 */
export function topFrames(photos: Photo[], picks: Map<string, Suggestion>, count: number): Set<string> {
  const entries = photos
    .map((photo, taken) => ({ photo, taken, order: TOP_ORDER.indexOf(picks.get(photo.id)?.pick ?? "drop") }))
    .filter(({ photo, order }) => order >= 0 && photo.flag !== -1)
    .map((entry) => {
      const kind = entry.photo.subject?.category ?? "none";
      return { ...entry, kind, aside: SUBJECTS.has(kind) ? 0 : 1, standing: standing(entry.photo), place: 0 };
    });
  // Where each frame stands among those of its tag and kind, 0 for the best to just under 1.
  const groups = new Map<string, typeof entries>();
  for (const entry of entries) {
    const key = `${entry.order}/${entry.kind}`;
    groups.set(key, [...(groups.get(key) ?? []), entry]);
  }
  for (const group of groups.values()) {
    group.sort((a, b) => b.standing - a.standing || a.taken - b.taken);
    group.forEach((entry, index) => (entry.place = index / group.length));
  }
  entries.sort(
    (a, b) => a.order - b.order || a.aside - b.aside || a.place - b.place || b.standing - a.standing || a.taken - b.taken
  );
  return new Set(entries.slice(0, Math.max(0, Math.floor(count))).map((entry) => entry.photo.id));
}

export type PickCounts = Record<Pick | "blurred" | "unsure", number>;

export function pickCounts(photos: Photo[], picks: Map<string, Suggestion>): PickCounts {
  const counts: PickCounts = { best: 0, second: 0, spare: 0, drop: 0, blurred: 0, unsure: 0 };
  for (const photo of photos) {
    const pick = pickOf(photo, picks);
    if (pick) counts[pick] += 1;
    if (blurredDrop(photo, picks)) counts.blurred += 1;
    if (unsureKeep(photo, picks)) counts.unsure += 1;
  }
  return counts;
}
