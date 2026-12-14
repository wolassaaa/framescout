/** The part of the window that hears the keys: one at a time. */
export type KeyOwner = "library" | "card" | "finish" | "export" | "sweep" | "review" | "shoot";

export interface Surfaces {
  /** A shoot is open. */
  shoot: boolean;
  /** Photos in the open shoot: the review and the sheet show only when there are some. */
  photos: number;
  /** The card import offer is up. */
  card: boolean;
  /** The finishing dialog is open. */
  finishing: boolean;
  /** The export dialog is open. */
  exporting: boolean;
  /** The review by burst, or the sheet of clear bursts (`sweep`), is open. */
  review: { sweep?: boolean } | null;
}

/**
 * Which surface the keys go to. Every one listens on the window, so each
 * must know when another is in front of it: a dialog (card import,
 * finishing, export) takes every key, and the review or the sheet behind
 * it hears none. Missing one here is how an Enter meant for the export
 * dialog confirmed a burst behind it, or every clear burst on the sheet.
 */
export function keyOwner(on: Surfaces): KeyOwner {
  if (on.card) return "card";
  if (!on.shoot) return "library";
  if (on.finishing) return "finish";
  if (on.exporting) return "export";
  if (on.review && on.photos > 0) return on.review.sweep ? "sweep" : "review";
  return "shoot";
}
