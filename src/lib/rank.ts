import type { Photo } from "../api";

/**
 * The looks at a frame, each catching what another misses:
 * - `judge`: for a car, the CLIP judge's chance that it is sharp. The only
 *   one that does not grow with texture, so it is the one to trust between
 *   a small far car or a fence and a large clean car.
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
export type Measure = "judge" | "focus" | "subject" | "sharpness";

export const MEASURES: Measure[] = ["judge", "focus", "subject", "sharpness"];

/**
 * Shares of the mean, over the looks a burst has. With the judge it is
 * 0.6 of it, and the others keep their 5 : 3 : 2.
 *
 * The judge came in after a look at 1,000 frames from the middle of 3.15
 * and 3.13 (2026-12-12): without it, in 14 of 34 bursts the best frame was
 * not the one the judge was surest of, and looked at side by side the
 * judge's was the sharper in 11 (the others a tie): `focus` had put a far
 * car or a fence first for its texture. With these shares the best frame
 * changed in 21 of 51 bursts: 10 for a sharper, larger or cleaner frame,
 * 11 for one as good, none for a worse one.
 */
export const WEIGHTS: Record<Measure, number> = { judge: 1.5, focus: 0.5, subject: 0.3, sharpness: 0.2 };

/** The judge's chance at which a car counts as sharp as can be: few read higher. */
const JUDGE_FULL = 0.86;

/** A detector score under this means the subject is cut, hidden or smeared beyond use, whatever the focus. */
export const WEAK_SUBJECT = 60;

/**
 * Where the camera focused, `focusEdge` under `blurred` is blurred and
 * under `soft` soft. `focus` only compares a burst's frames (a Laplacian
 * variance mostly counts texture), so a burst all of it blurred still had a
 * best frame; this says whether that frame is any good.
 *
 * A car has hard edges everywhere (wheels, wings, lettering), so it reads
 * higher than a face at the same sharpness, and its lines sit higher. Set
 * on frames of 3.14 looked at side by side at preview size (2026-12-11;
 * 64, then 356 more): under 1.6 every frame was smeared, out of focus or
 * aimed at nothing; cars from 1.6 to 2.2 were nearly all smeared and from
 * 2.2 to 3.2 some still were, while faces from 2.2 were sharp. A fence in
 * front of the car reads as the fence, so those frames read sharp.
 */
export const EDGE_LINES = {
  car: { blurred: 2.2, soft: 3.2 },
  other: { blurred: 1.6, soft: 2.2 }
} as const;

/** The lines for a frame: a car's when the detector found one, else the lower ones. */
export function edgeLines(photo: Pick<Photo, "subject">): { blurred: number; soft: number } {
  return photo.subject?.category === "car" ? EDGE_LINES.car : EDGE_LINES.other;
}

export type Sharp = "blurred" | "soft" | "sharp";

/**
 * The CLIP judge's chance that a car is sharp (`Subject.sharp`): under
 * `blurred` the car is blurred; under `soft` the judge cannot tell, and
 * the frame is not preferred to one it is sure of.
 *
 * `blurred` was set on 143 cars of 3.15 and 3.13 labelled by eye
 * (2026-12-12), drawn evenly across the judge's range from cars the edge
 * measure over the box calls sharp, so the judge alone decides: of 53
 * under 0.36, 48 were blurred (smeared, out of focus, or behind a fence
 * the camera had focused on); of 40 between 0.36 and 0.48, 23 were, and
 * no line parts them.
 *
 * `soft` was 0.48 on those labels (2 of 50 above it blurred), and was
 * raised after a look at 96 cars nobody had seen, drawn from both shoots
 * once they were judged again: between 0.48 and 0.56 a third were still
 * smeared by panning (8 of 24, 4 more too small to call); above 0.56,
 * 1 of 24 was.
 */
export const JUDGE_LINES = { blurred: 0.36, soft: 0.56 } as const;

/**
 * The looks at whether a frame is sharp, each catching what another misses:
 * - `judge`: the CLIP judge on a car. Sees through a fence, where both
 *   edge measures read the wire; misses a slight smear.
 * - `body`: the edge measure over the car's box. Reads the car itself
 *   wherever the camera's points fell; fooled by a fence in front.
 * - `focus`: the edge measure at the camera's AF points.
 */
export type SharpLook = "judge" | "body" | "focus";

export interface SharpRead {
  look: SharpLook;
  value: number;
  sharp: Sharp;
  lines: { blurred: number; soft: number };
}

const SHARPS: Sharp[] = ["blurred", "soft", "sharp"];

/**
 * Every look at the frame's sharpness there is. A car is judged on the car:
 * unless the camera's points are mostly on it (`focusOnSubject`), what they
 * read is left out.
 */
export function sharpLooks(photo: Pick<Photo, "score" | "subject">): SharpRead[] {
  const looks: SharpRead[] = [];
  const add = (look: SharpLook, value: number | null | undefined, lines: { blurred: number; soft: number }) => {
    if (typeof value !== "number") return;
    looks.push({ look, value, lines, sharp: value < lines.blurred ? "blurred" : value < lines.soft ? "soft" : "sharp" });
  };
  if (photo.subject?.category === "car") {
    add("judge", photo.subject.sharp, JUDGE_LINES);
    add("body", photo.subject.edge, EDGE_LINES.car);
  }
  if (!looks.length || focusOnSubject(photo)) add("focus", photo.score?.focusEdge, edgeLines(photo));
  return looks;
}

/** The look that reads the frame worst, the first of them; null when there is none. */
export function worstLook(photo: Pick<Photo, "score" | "subject">): SharpRead | null {
  let worst: SharpRead | null = null;
  for (const look of sharpLooks(photo)) {
    if (!worst || SHARPS.indexOf(look.sharp) < SHARPS.indexOf(worst.sharp)) worst = look;
  }
  return worst;
}

/**
 * How sharp the frame is: the worst its looks read, since the car has to
 * be sharp and the camera has to have focused on it. Null when unknown.
 */
export function howSharp(photo: Pick<Photo, "score" | "subject">): Sharp | null {
  return worstLook(photo)?.sharp ?? null;
}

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

/** The share of the camera's AF box that must lie on the subject's box for what it reads to be about the subject. */
const ON_SUBJECT = 0.5;

/**
 * Whether the camera's AF box lies mostly on the subject's box (grown as in
 * `focusOffSubject`). True when either box is unknown.
 *
 * Points that only brush the car read the track or the fence beside it. Of
 * the cars of 3.14 that the judge and the edge measure over the box both
 * called sharp, the points read 19 as blurred (2026-12-12): 15 with under
 * half the AF box on the car, and of 10 looked at, 7 were sharp cars, 2
 * could not be told and 1 was smeared, which the points had read off the
 * track.
 */
export function focusOnSubject(photo: Pick<Photo, "score" | "subject">): boolean {
  const focus = photo.score?.focusBox as Box | null | undefined;
  const subject = photo.subject?.box as Box | null | undefined;
  if (!focus || !subject) return true;
  const [sx, sy, sw, sh] = subject;
  const [left, top, right, bottom] = [sx - sw / 10, sy - sh / 10, sx + sw * 1.1, sy + sh * 1.1];
  const [fx, fy, fw, fh] = focus;
  if (!(fw > 0) || !(fh > 0)) return false;
  const wide = Math.min(fx + fw, right) - Math.max(fx, left);
  const high = Math.min(fy + fh, bottom) - Math.max(fy, top);
  return wide > 0 && high > 0 && (wide * high) / (fw * fh) >= ON_SUBJECT;
}

/**
 * The share of a burst's frames that must be cars the judge has looked at
 * for the judge to rank it, once the detector has seen them all. In a burst
 * of cars the odd frame is one the car had left or someone walked into (6
 * of 73 bursts with cars in 1,200 frames of 3.14 and 3.15, 2026-12-12); it
 * counts nothing on the judge's look, and a good frame of another subject
 * still makes the burst uncertain.
 */
const JUDGED_SHARE = 0.7;

/** The judge's chance that the frame's car is sharp; undefined when it is not a car or the judge has not looked. */
function judgeOf(photo: Pick<Photo, "subject">): number | undefined {
  const sharp = photo.subject?.category === "car" ? photo.subject.sharp : undefined;
  return typeof sharp === "number" ? sharp : undefined;
}

/** The judge's chance on the scale the mean uses: 0 at the line under which a car is blurred, 1 at `JUDGE_FULL`. */
function judgeShare(sharp: number | null | undefined): number {
  if (typeof sharp !== "number") return 0;
  return Math.min(1, Math.max(0, (sharp - JUDGE_LINES.blurred) / (JUDGE_FULL - JUDGE_LINES.blurred)));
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
    if (measure === "judge") {
      const judged = frames.filter((photo) => typeof judgeOf(photo) === "number").length;
      return frames.every((photo) => photo.subject) && judged >= JUDGED_SHARE * frames.length;
    }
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
  /** Blurred frames (`howSharp`): ranked below every other. */
  blurred: Set<string>;
  /** Frames that are soft, or that the judge cannot tell: ranked below the sharp ones. */
  soft: Set<string>;
}

export function rankBurst(burst: Photo[]): Ranking {
  const measures = measuresOf(burst);
  const best = (pick: (photo: Photo) => number | null | undefined) =>
    Math.max(0, ...burst.map((photo) => pick(photo) ?? 0));
  const bestFocus = best((photo) => photo.score?.focus);
  const bestSharpness = best((photo) => photo.score?.sharpness);
  const total = measures.reduce((sum, measure) => sum + WEIGHTS[measure], 0);
  const ranking: Ranking = {
    measures,
    value: new Map(),
    weak: new Set(),
    off: new Set(),
    blurred: new Set(),
    soft: new Set()
  };
  for (const photo of burst) {
    if (!measures.length || unmeasured(photo)) {
      ranking.value.set(photo.id, null);
      continue;
    }
    const off = measures.includes("subject") && focusOffSubject(photo);
    if (off) ranking.off.add(photo.id);
    if (measures.includes("subject") && photo.subject!.score < WEAK_SUBJECT) ranking.weak.add(photo.id);
    const sharp = howSharp(photo);
    if (sharp === "blurred") ranking.blurred.add(photo.id);
    if (sharp === "soft") ranking.soft.add(photo.id);
    const looks: Record<Measure, number> = {
      judge: judgeShare(judgeOf(photo)),
      focus: shareOfBest(photo.score?.focus ?? 0, bestFocus),
      subject: (photo.subject?.score ?? 0) / 100,
      sharpness: shareOfBest(photo.score?.sharpness ?? 0, bestSharpness)
    };
    ranking.value.set(photo.id, measures.reduce((sum, measure) => sum + WEIGHTS[measure] * looks[measure], 0) / total);
  }
  return ranking;
}

/**
 * What `ranked` sorts by: sharp usable frames, then soft or doubtful ones,
 * then weak ones, then blurred ones, each by their mean; -1 when unmeasured.
 */
export function rankKeys(ranking: Ranking): Map<string, number> {
  const keys = new Map<string, number>();
  for (const [id, value] of ranking.value) {
    const tier = ranking.blurred.has(id) ? 0 : ranking.weak.has(id) ? 1 : ranking.soft.has(id) ? 2 : 3;
    keys.set(id, value === null ? -1 : value + tier);
  }
  return keys;
}
