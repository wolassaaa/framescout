import type { Photo } from "../api";

export type Flag = -1 | 0 | 1;
export const COLORS = ["red", "yellow", "green", "blue", "purple"] as const;
export type ColorLabel = (typeof COLORS)[number];

export interface Marks {
  flag: Flag;
  rating: number;
  color: ColorLabel | null;
}

/** One photo's decision before and after a change, so it can be undone. */
export interface MarkChange {
  id: string;
  before: Marks;
  after: Marks;
}

export interface History {
  past: MarkChange[][];
  future: MarkChange[][];
}

export const HISTORY_LIMIT = 300;
export const emptyHistory = (): History => ({ past: [], future: [] });

export const marksOf = (photo: Photo): Marks => ({
  flag: (photo.flag ?? 0) as Flag,
  rating: photo.rating ?? 0,
  color: (photo.color ?? null) as ColorLabel | null
});

const sameMarks = (a: Marks, b: Marks) => a.flag === b.flag && a.rating === b.rating && a.color === b.color;

/** What a key press does to one photo's marks. */
export type MarkEdit =
  | { kind: "flag"; flag: Flag }
  | { kind: "rating"; rating: number }
  | { kind: "color"; color: ColorLabel };

export function editMarks(marks: Marks, edit: MarkEdit): Marks {
  switch (edit.kind) {
    case "flag":
      return { ...marks, flag: edit.flag };
    case "rating":
      return { ...marks, rating: edit.rating };
    case "color":
      // Pressing the same colour again takes it off, as in Lightroom.
      return { ...marks, color: marks.color === edit.color ? null : edit.color };
  }
}

/**
 * Stars or a colour label: the person picked the photo out by hand, so it
 * counts as kept by hand even before it is flagged.
 */
export const pickedByHand = (marks: { rating: number; color: string | null }) => marks.rating > 0 || marks.color != null;

/**
 * A batch of changes with every reject of a photo picked out by hand
 * (`pickedByHand`) taken out: those photos are left as they are, and
 * `spared` says which, so the interface can say how many. A mark that
 * rejects many photos at once must never take one the person starred.
 */
export function spareHandPicked(changes: MarkChange[]): { changes: MarkChange[]; spared: MarkChange[] } {
  const spared = changes.filter((change) => change.after.flag === -1 && change.before.flag !== -1 && pickedByHand(change.before));
  if (!spared.length) return { changes, spared };
  return { changes: changes.filter((change) => !spared.includes(change)), spared };
}

/**
 * The changes a key press makes to the photos it goes on. On more than one
 * photo it is a batch, and a batch reject passes over the photos picked out
 * by hand (`spareHandPicked`); one photo is the person's own choice.
 */
export function planMark(targets: Photo[], edit: MarkEdit): { changes: MarkChange[]; spared: number } {
  const changes = planChanges(targets, edit);
  if (targets.length < 2) return { changes, spared: 0 };
  const batch = spareHandPicked(changes);
  return { changes: batch.changes, spared: batch.spared.length };
}

/** The changes an edit makes to a set of photos; unchanged photos are left out. */
export function planChanges(targets: Photo[], edit: MarkEdit): MarkChange[] {
  const changes: MarkChange[] = [];
  // A colour applied to several photos goes on all of them unless all already have it.
  const colourOff =
    edit.kind === "color" && targets.length > 1 && targets.every((photo) => photo.color === edit.color);
  for (const photo of targets) {
    const before = marksOf(photo);
    const after =
      edit.kind === "color" && targets.length > 1
        ? { ...before, color: colourOff ? null : edit.color }
        : editMarks(before, edit);
    if (!sameMarks(before, after)) changes.push({ id: photo.id, before, after });
  }
  return changes;
}

export function record(history: History, changes: MarkChange[]): History {
  if (!changes.length) return history;
  const past = [...history.past, changes];
  return { past: past.length > HISTORY_LIMIT ? past.slice(-HISTORY_LIMIT) : past, future: [] };
}

/** Steps back once; returns the marks to restore, or null when there is nothing to undo. */
export function undo(history: History): { history: History; restore: Array<[string, Marks]>; ids: string[] } | null {
  const last = history.past.at(-1);
  if (!last) return null;
  return {
    history: { past: history.past.slice(0, -1), future: [...history.future, last] },
    restore: last.map((change) => [change.id, change.before]),
    ids: last.map((change) => change.id)
  };
}

export function redo(history: History): { history: History; restore: Array<[string, Marks]>; ids: string[] } | null {
  const next = history.future.at(-1);
  if (!next) return null;
  return {
    history: { past: [...history.past, next], future: history.future.slice(0, -1) },
    restore: next.map((change) => [change.id, change.after]),
    ids: next.map((change) => change.id)
  };
}

/** Returns a new photo list with marks replaced; photos not in `marks` are reused as-is. */
export function withMarks(photos: Photo[], marks: Map<string, Marks>): Photo[] {
  if (!marks.size) return photos;
  return photos.map((photo) => {
    const next = marks.get(photo.id);
    return next ? { ...photo, ...next } : photo;
  });
}
