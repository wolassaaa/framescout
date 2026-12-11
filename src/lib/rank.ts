import type { Photo } from "../api";

/**
 * Three looks at a frame, each catching what another misses:
 * - `focus`: how sharp it is at the AF points the camera reports in focus.
 *   Sits on what the camera tracked, but says nothing when the point slid
 *   off the subject or the camera recorded none.
 * - `subject`: the detector's score. Knows a car cut by the frame or hidden
 *   behind a head, but its sharpness parts saturate, so most bursts tie.
 * - `sharpness`: the sharpest part of the frame. Always there, but often
 *   the background.
 * A burst is ranked by their weighted mean, over the looks every frame has
 * had, so frames are always compared on the same ones.
 */
export type Measure = "focus" | "subject" | "sharpness";

export const MEASURES: Measure[] = ["focus", "subject", "sharpness"];

export const WEIGHTS: Record<Measure, number> = { focus: 0.5, subject: 0.3, sharpness: 0.2 };

/** A detector score under this means the subject is cut, hidden or smeared beyond use, whatever the focus. */
export const WEAK_SUBJECT = 60;

/** Sharpness at or under an eighth of the burst's best counts 0 (log scale between). */
const RANGE = Math.log(8);

/** Share of the burst's best on a log scale: 1 for the best, 0 for an eighth of it or less. */
export function shareOfBest(value: number, best: number): number {
  if (!(value > 0) || !(best > 0)) return 0;
  return Math.min(1, Math.max(0, 1 + Math.log(value / best) / RANGE));
}

type Box = [number, number, number, number];

/**
 * Whether the camera's AF box misses the subject's box altogether (the
 * subject's box grown by a tenth of its size on each side, for the edge of
 * a wing or a helmet). False when either box is unknown. Shown, not scored:
 * on 600 frames of 3.13 (2026-12-11) a third missed, and looked at, the
 * camera was right as often as the detector (a car on a screen boxed, the
 * other of two cars, the other of two people), and sometimes the camera
 * was not (its points on a banner behind the car). Only the person can
 * tell which looked at the right thing.
 */
export function focusOffSubject(photo: Pick<Photo, "score" | "subject">): boolean {
  const focus = photo.score?.focusBox as Box | null | undefined;
  const subject = photo.subject?.box as Box | null | undefined;
  if (!focus || !subject) return false;
  const [sx, sy, sw, sh] = subject;
  const [left, top, right, bottom] = [sx - sw / 10, sy - sh / 10, sx + sw * 1.1, sy + sh * 1.1];
  const [fx, fy, fw, fh] = focus;
  return fx + fw <= left || fx >= right || fy + fh <= top || fy >= bottom;
}

/** A frame nothing has looked at yet: it ranks last and does not hold the others back. */
const unmeasured = (photo: Photo) => !photo.score && !photo.subject;

/**
 * The looks every frame of the burst has had, leaving out frames nothing
 * has looked at yet. The camera naming no AF point counts as a look that
 * found nothing.
 */
export function measuresOf(burst: Photo[]): Measure[] {
  const frames = burst.filter((photo) => !unmeasured(photo));
  if (!frames.length) return [];
  const measured = frames.every((photo) => photo.score);
  return MEASURES.filter((measure) => {
    if (measure === "subject") return frames.every((photo) => photo.subject);
    if (measure === "sharpness") return measured;
    return measured && frames.some((photo) => typeof photo.score?.focus === "number");
  });
}

export interface Ranking {
  measures: Measure[];
  /** Each frame's weighted mean, 0 to 1; null when the burst has no look in common. */
  value: Map<string, number | null>;
  /** Frames the detector scores under `WEAK_SUBJECT`: ranked below the usable ones. */
  weak: Set<string>;
  /** Frames whose AF box misses the detector's box: see `focusOffSubject`. */
  off: Set<string>;
}

export function rankBurst(burst: Photo[]): Ranking {
  const measures = measuresOf(burst);
  const best = (pick: (photo: Photo) => number | null | undefined) =>
    Math.max(0, ...burst.map((photo) => pick(photo) ?? 0));
  const bestFocus = best((photo) => photo.score?.focus);
  const bestSharpness = best((photo) => photo.score?.sharpness);
  const total = measures.reduce((sum, measure) => sum + WEIGHTS[measure], 0);
  const ranking: Ranking = { measures, value: new Map(), weak: new Set(), off: new Set() };
  for (const photo of burst) {
    if (!measures.length || unmeasured(photo)) {
      ranking.value.set(photo.id, null);
      continue;
    }
    const off = measures.includes("subject") && focusOffSubject(photo);
    if (off) ranking.off.add(photo.id);
    if (measures.includes("subject") && photo.subject!.score < WEAK_SUBJECT) ranking.weak.add(photo.id);
    const looks: Record<Measure, number> = {
      focus: shareOfBest(photo.score?.focus ?? 0, bestFocus),
      subject: (photo.subject?.score ?? 0) / 100,
      sharpness: shareOfBest(photo.score?.sharpness ?? 0, bestSharpness)
    };
    ranking.value.set(photo.id, measures.reduce((sum, measure) => sum + WEIGHTS[measure] * looks[measure], 0) / total);
  }
  return ranking;
}

/** What `ranked` sorts by: usable frames above weak ones, each by their mean; -1 when unmeasured. */
export function rankKeys(ranking: Ranking): Map<string, number> {
  const keys = new Map<string, number>();
  for (const [id, value] of ranking.value) keys.set(id, value === null ? -1 : value + (ranking.weak.has(id) ? 0 : 1));
  return keys;
}
