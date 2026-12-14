import type { Photo } from "../api";
import { marksOf, pickedByHand, type Flag, type MarkChange } from "./marks";
import { measuresOf, rankBurst, rankKeys, howSharp, type Measure } from "./rank";

/** A decision made by hand for one frame while its burst is reviewed. */
export type Manual = "keep" | "reject";

/** How many frames of a burst are kept unless told otherwise: 1 of up to 5, 2 of up to 20, 3 of more. */
export function defaultKeep(size: number): number {
  return size <= 5 ? 1 : size <= 20 ? 2 : 3;
}

/**
 * How many frames of `burst` are kept unless told otherwise: `defaultKeep`,
 * but never a frame blurred where the camera focused. A burst blurred
 * throughout keeps none: the person sees it, as an uncertain burst.
 */
export function keepFor(burst: Photo[]): number {
  const usable = burst.filter((photo) => howSharp(photo) !== "blurred").length;
  return Math.min(defaultKeep(burst.length), usable);
}

/** The shoot's bursts in the order they were taken. A single frame is a burst of one. */
export function burstsOf(photos: Photo[]): Photo[][] {
  const bursts: Photo[][] = [];
  const at = new Map<number, number>();
  for (const photo of photos) {
    let index = at.get(photo.burst);
    if (index === undefined) {
      index = bursts.push([]) - 1;
      at.set(photo.burst, index);
    }
    bursts[index].push(photo);
  }
  return bursts;
}

/**
 * What each frame of a burst is ranked by (`rank`): the weighted mean of the
 * sharpness at the AF points, the detector's score and the sharpest part of
 * the frame, over the looks every frame has had, with frames whose subject
 * is unusable below the rest. A frame without any look ranks last.
 */
export function burstScores(burst: Photo[]): Map<string, number> {
  return rankKeys(rankBurst(burst));
}

/** Best score first; frames with the same score stay in the order they were taken. */
export function ranked(burst: Photo[], scores: Map<string, number>): Photo[] {
  return burst
    .map((photo, taken) => ({ photo, taken, score: scores.get(photo.id) ?? -1 }))
    .sort((a, b) => b.score - a.score || a.taken - b.taken)
    .map((entry) => entry.photo);
}

/** What confirming would do with the frame at `rank`: what was set by hand, else kept if among the first `keep`. */
export function outcome(photoId: string, rank: number, keep: number, manual: Map<string, Manual>): Manual {
  return manual.get(photoId) ?? (rank < keep ? "keep" : "reject");
}

/**
 * The marks to store when a burst is confirmed: the first `keep` frames of
 * `order` and the ones kept by hand are kept, the rest rejected; a frame
 * decided by hand goes the way it was decided. Stars and colours stay.
 * Frames already marked that way are left out. The list is one change, so
 * one undo takes the whole burst back.
 */
export function confirmBurst(order: Photo[], keep: number, manual: Map<string, Manual>): MarkChange[] {
  const changes: MarkChange[] = [];
  order.forEach((photo, rank) => {
    const before = marksOf(photo);
    const flag: Flag = outcome(photo.id, rank, keep, manual) === "keep" ? 1 : -1;
    if (before.flag !== flag) changes.push({ id: photo.id, before, after: { ...before, flag } });
  });
  return changes;
}

/**
 * What Enter does to the burst on show: confirm it, or first warn that it
 * would reject every frame. A burst of two or more that the ranking calls
 * blurred throughout (`keepFor` 0) keeps nothing as proposed, and in a
 * pilot such bursts held a usable, slightly soft best frame; in a run of
 * Enter, Enter, Enter one press must not throw the whole burst away. So the
 * first Enter there only warns, and a second one (`warned`) confirms. Once
 * the person keeps a frame (] or P, or one kept by hand before) the burst
 * is no longer rejected whole, and Enter confirms as anywhere else. What is
 * kept on screen decides, not `keepFor` now: the review settles its line
 * when the burst opens, and readings arriving later must not turn the
 * warning off; [ down to nothing warns too.
 */
export function enterAction(burst: Photo[], kept: number, warned: boolean): "confirm" | "warn" {
  return burst.length > 1 && kept === 0 && !warned ? "warn" : "confirm";
}

/**
 * The burst an undo went back on: the one holding the first photo it
 * restored, or -1. The review shows that burst again, so what was taken
 * back is in front of the person and not a burst behind them.
 */
export function burstHolding(bursts: Photo[][], ids: readonly string[]): number {
  const first = ids[0];
  return first === undefined ? -1 : bursts.findIndex((burst) => burst.some((photo) => photo.id === first));
}

/** Every frame of the burst is kept or rejected. */
export const decided = (burst: Photo[]) => burst.every((photo) => photo.flag !== 0);

/**
 * The frames of a burst that are decided by hand, and which way. What was
 * decided in this review (`touched`) goes first; `null` there frees a frame
 * to follow the preselection. Otherwise a frame says what it is marked as
 * now: one kept or rejected earlier counts as decided by hand, and stops
 * counting when that mark is taken back. A frame given stars or a colour
 * label and no flag counts as kept by hand (`pickedByHand`): the person
 * picked it out, so confirming the burst never rejects it.
 */
export function standing(burst: Photo[], touched: Map<string, Manual | null> = new Map()): Map<string, Manual> {
  const decided = new Map<string, Manual>();
  for (const photo of burst) {
    const way = touched.has(photo.id)
      ? touched.get(photo.id)
      : photo.flag === 1
        ? "keep"
        : photo.flag === -1
          ? "reject"
          : pickedByHand(photo)
            ? "keep"
            : null;
    if (way) decided.set(photo.id, way);
  }
  return decided;
}

/**
 * The keep line moved one frame (] keeps one more, [ one fewer): the new
 * count and what stands decided in this review; null at either end. A frame
 * decided by hand that the line crosses follows the line again, so ] takes
 * in a frame X turned down and [ lets go of one kept on an earlier pass.
 * Not a frame kept for its stars or colour (`pickedByHand`) that this review
 * has not touched: moving the line is no decision about that photo, so it
 * stays kept, and ] then [ never turns it into a reject. Only P, X or U on
 * the frame itself decides it here.
 */
export function moveLine(
  order: Photo[],
  keep: number,
  touched: Map<string, Manual | null>,
  by: 1 | -1
): { keep: number; touched: Map<string, Manual | null> } | null {
  const next = Math.min(order.length, Math.max(0, keep + by));
  if (next === keep) return null;
  const crossed = order[by > 0 ? keep : keep - 1];
  if (!crossed) return { keep: next, touched };
  const way = standing([crossed], touched).get(crossed.id);
  const starred = way === "keep" && pickedByHand(crossed) && !touched.has(crossed.id);
  return { keep: next, touched: way && !starred ? new Map(touched).set(crossed.id, null) : touched };
}

/** A burst as it was when the review opened it. */
export interface Opened {
  /** Tells this burst from another, and from itself with frames added or gone. */
  key: string;
  /** The frames' ids, best first. Settled here: scores that arrive later do not move a frame under the user's eyes. */
  order: string[];
  /** Whether the detector had looked at every frame: what the clear bursts are judged on. */
  scored: boolean;
  /** The looks the order is made from. */
  measures: Measure[];
  /** How many frames are preselected. */
  keep: number;
}

export function opened(burst: Photo[]): Opened {
  return {
    key: `${burst[0]?.id ?? ""}:${burst.length}`,
    order: ranked(burst, burstScores(burst)).map((photo) => photo.id),
    scored: burst.length > 0 && burst.every((photo) => photo.subject),
    measures: measuresOf(burst),
    keep: keepFor(burst)
  };
}

export type ReviewAction =
  | "confirm"
  | "next"
  | "previous"
  | "back"
  | "forward"
  | "fewer"
  | "more"
  | "keep"
  | "reject"
  | "auto"
  | "full"
  | "whole"
  | "escape"
  | "boxes"
  | "undo"
  | "sweep";

interface Pressed {
  key: string;
  ctrlKey: boolean;
  metaKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  repeat: boolean;
}

const REVIEW_KEYS: Record<string, ReviewAction> = {
  enter: "confirm",
  arrowleft: "back",
  arrowup: "back",
  arrowright: "forward",
  arrowdown: "forward",
  "[": "fewer",
  "]": "more",
  p: "keep",
  x: "reject",
  u: "auto",
  z: "full",
  " ": "whole",
  a: "sweep",
  o: "boxes",
  escape: "escape"
};

/**
 * What a key does in the review, or null. Nothing while the review is not
 * `active` (a dialog is in front of it). A key held down does not confirm
 * burst after burst: only the first Enter counts.
 */
export function reviewAction(event: Pressed, active: boolean): ReviewAction | null {
  if (!active || event.altKey) return null;
  const key = event.key.toLowerCase();
  if (event.ctrlKey || event.metaKey) return key === "z" && !event.shiftKey ? "undo" : null;
  if (key === "tab") return event.shiftKey ? "previous" : "next";
  const action = REVIEW_KEYS[key] ?? null;
  return action === "confirm" && event.repeat ? null : action;
}

interface Size {
  width: number;
  height: number;
}

/** How much of the stage the subject's box may fill: 1.5 leaves a quarter of its size free on each side. */
const ROOM = 1.5;

/**
 * How to show a picture so its subject fills the stage: the scale relative
 * to fitting the whole picture (`shown` is its size when fitted), never
 * under 1 or over `most` (where the picture runs out of pixels), and the
 * point of the picture, as shares of it, that goes to the stage's middle.
 */
export function zoomOn(
  box: [number, number, number, number] | null | undefined,
  stage: Size,
  shown: Size,
  most: number
): { scale: number; centre: [number, number] } {
  if (!box || box[2] <= 0 || box[3] <= 0 || shown.width <= 0 || shown.height <= 0) return { scale: 1, centre: [0.5, 0.5] };
  const fill = Math.min(stage.width / (box[2] * ROOM * shown.width), stage.height / (box[3] * ROOM * shown.height));
  return {
    scale: Math.min(Math.max(1, most), Math.max(1, fill)),
    centre: [box[0] + box[2] / 2, box[1] + box[3] / 2]
  };
}
