import type { Photo } from "../api";
import { marksOf, type Flag, type MarkChange } from "./marks";

/** A decision made by hand for one frame while its burst is reviewed. */
export type Manual = "keep" | "reject";

/** How many frames of a burst are kept unless told otherwise: 1 of up to 5, 2 of up to 20, 3 of more. */
export function defaultKeep(size: number): number {
  return size <= 5 ? 1 : size <= 20 ? 2 : 3;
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

/** A detector score under this means the subject is cut, hidden or smeared beyond use, whatever the focus. */
export const WEAK_SUBJECT = 60;

/** Above any sharpness at the AF points, so a usable subject always ranks above a weak one. */
const USABLE = 1e7;

/** What a burst is ranked by: see [`burstScores`]. */
export type Basis = "focus" | "subject" | "sharpness";

export function basisOf(burst: Photo[]): Basis {
  if (burst.some((photo) => typeof photo.score?.focus === "number")) return "focus";
  return burst.length > 0 && burst.every((photo) => photo.subject) ? "subject" : "sharpness";
}

/**
 * What each frame of a burst is ranked by. When the camera says where it
 * focused, the sharpness there: the detector's scores bunch at the top
 * (most bursts tie for first) and the frame's sharpest part is often the
 * background, while the AF points sit on what the camera tracked. A frame
 * the detector scores under `WEAK_SUBJECT` ranks below the usable ones.
 * Without AF points, the detector's score when it has looked at every
 * frame, otherwise the quick pass's sharpness. The measures do not compare,
 * so a burst is never ranked by a mix. A frame without a measure ranks
 * below every measured one.
 */
export function burstScores(burst: Photo[]): Map<string, number> {
  const basis = basisOf(burst);
  return new Map(
    burst.map((photo) => {
      if (basis === "focus") {
        const focus = photo.score?.focus;
        if (typeof focus !== "number") return [photo.id, -1];
        const weak = photo.subject !== null && photo.subject !== undefined && photo.subject.score < WEAK_SUBJECT;
        return [photo.id, (weak ? 0 : USABLE) + focus];
      }
      return [photo.id, basis === "subject" ? (photo.subject?.score ?? -1) : (photo.score?.sharpness ?? -1)];
    })
  );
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

/** Every frame of the burst is kept or rejected. */
export const decided = (burst: Photo[]) => burst.every((photo) => photo.flag !== 0);

/**
 * The frames of a burst that are decided by hand, and which way. What was
 * decided in this review (`touched`) goes first; `null` there frees a frame
 * to follow the preselection. Otherwise a frame says what it is marked as
 * now: one kept or rejected earlier counts as decided by hand, and stops
 * counting when that mark is taken back.
 */
export function standing(burst: Photo[], touched: Map<string, Manual | null> = new Map()): Map<string, Manual> {
  const decided = new Map<string, Manual>();
  for (const photo of burst) {
    const way = touched.has(photo.id) ? touched.get(photo.id) : photo.flag === 1 ? "keep" : photo.flag === -1 ? "reject" : null;
    if (way) decided.set(photo.id, way);
  }
  return decided;
}

/** A burst as it was when the review opened it. */
export interface Opened {
  /** Tells this burst from another, and from itself with frames added or gone. */
  key: string;
  /** The frames' ids, best first. Settled here: scores that arrive later do not move a frame under the user's eyes. */
  order: string[];
  /** Whether the detector had looked at every frame: what the clear bursts are judged on. */
  scored: boolean;
  /** What the order is by. */
  basis: Basis;
  /** How many frames are preselected. */
  keep: number;
}

export function opened(burst: Photo[]): Opened {
  return {
    key: `${burst[0]?.id ?? ""}:${burst.length}`,
    order: ranked(burst, burstScores(burst)).map((photo) => photo.id),
    scored: burst.length > 0 && burst.every((photo) => photo.subject),
    basis: basisOf(burst),
    keep: defaultKeep(burst.length)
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
