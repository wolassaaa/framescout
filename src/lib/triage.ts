import type { Collection, Photo } from "../api";
import { burstsOf, confirmBurst, keepFor, opened, outcome, type Manual, type Opened } from "./burstReview";
import { spareHandPicked, type MarkChange } from "./marks";
import { measuresOf, shareOfBest, howSharp } from "./rank";

/**
 * Exception review: bursts whose proposal is safe to take as it stands are
 * confirmed together after one look at what they keep; only the others are
 * reviewed burst by burst.
 *
 * The detector's scores bunch up near the top (on the G:\f1 library half
 * the frames score 95 or more, and half the bursts tie at the keep line),
 * so a burst cannot be called clear by how far its best frame leads. It is
 * clear when the frames it keeps are good pictures of one subject and the
 * frames it rejects score no higher. That does not make every reject a
 * near-twin: the detector does not see a head in front of the car, so an
 * unblocked frame can go while a blocked one stays. Rejects are sampled
 * before the holding folder is emptied (examples/audit_holding.rs).
 */

/** A kept frame under this score makes its burst uncertain. */
export const GOOD_SCORE = 80;

/** Bursts reviewed one by one before the clear ones may be confirmed together. */
export const CALIBRATION_BURSTS = 100;

/** The share of those that must have been confirmed without a change. */
export const CALIBRATION_RATE = 0.8;

export type Doubt =
  | "unscored"
  | "severalCars"
  | "noSubject"
  | "weak"
  | "mixed"
  | "otherSubject"
  | "disagree"
  | "allBlurred"
  | "soft"
  | "touched";

/**
 * A kept frame this far down the burst's best on one look (share on the log
 * scale of `rank.shareOfBest`, so 0.5 is about a third of the best) while
 * the other looks kept it: the looks disagree, and the person should see it.
 */
export const DISAGREE_BELOW = 0.5;

export type Triage = { clear: true } | { clear: false; why: Doubt };

const SUBJECTS = new Set(["car", "people"]);

/**
 * Each car photo's collection, named by the collection's cover, from the
 * shoot's collections (cars grouped by what they look like). Empty until
 * they are worked out.
 */
export function carGroups(collections: ReadonlyArray<Pick<Collection, "cover" | "photos">>): Map<string, string> {
  const groups = new Map<string, string>();
  for (const collection of collections) for (const id of collection.photos) groups.set(id, collection.cover);
  return groups;
}

/** Frames of a burst one collection must hold to count as a car of its own: one alone may be the grouping's noise. */
export const CAR_FRAMES = 2;

/**
 * Whether a burst shows more than one car: its car frames fall into two or
 * more collections, each holding at least `CAR_FRAMES` of them. A burst is
 * one press of the shutter, not one car: a pack through a corner keeps
 * frames of one car and would reject the others as near-twins of it.
 * False without collections, as before they existed.
 */
export function severalCars(burst: Photo[], groups: ReadonlyMap<string, string>): boolean {
  if (!groups.size) return false;
  const frames = new Map<string, number>();
  for (const photo of burst) {
    const group = photo.subject?.category === "car" ? groups.get(photo.id) : undefined;
    if (group !== undefined) frames.set(group, (frames.get(group) ?? 0) + 1);
  }
  return [...frames.values()].filter((count) => count >= CAR_FRAMES).length >= 2;
}

/**
 * Whether a burst's proposal can be confirmed with the clear ones, or why
 * not. `marks` false judges the burst as if nothing were marked yet.
 * `groups` (`carGroups`) tells a burst of several cars, which is never clear.
 */
export function triage(burst: Photo[], marks = true, groups: ReadonlyMap<string, string> = new Map()): Triage {
  if (burst.length === 0 || !burst.every((photo) => photo.subject)) return { clear: false, why: "unscored" };
  if (marks && burst.some((photo) => photo.flag !== 0)) return { clear: false, why: "touched" };
  if (severalCars(burst, groups)) return { clear: false, why: "severalCars" };
  const byId = new Map(burst.map((photo) => [photo.id, photo]));
  const shown = opened(burst);
  const order = shown.order.map((id) => byId.get(id)!);
  if (shown.keep === 0) return { clear: false, why: "allBlurred" };
  const kept = order.slice(0, shown.keep);
  const category = kept[0].subject!.category;
  if (!SUBJECTS.has(category)) return { clear: false, why: "noSubject" };
  if (kept.some((photo) => photo.subject!.score < GOOD_SCORE)) return { clear: false, why: "weak" };
  if (kept.some((photo) => photo.subject!.category !== category)) return { clear: false, why: "mixed" };
  const other = order
    .slice(shown.keep)
    .some(({ subject }) => subject!.category !== category && SUBJECTS.has(subject!.category) && subject!.score >= GOOD_SCORE);
  if (other) return { clear: false, why: "otherSubject" };
  if (kept.some((photo) => howSharp(photo) === "soft")) return { clear: false, why: "soft" };
  if (burst.length > 1 && disagrees(burst, kept)) return { clear: false, why: "disagree" };
  return { clear: true };
}

/**
 * Whether a kept frame is far behind the burst's best on the sharpness the
 * ranking leans on: at the AF points when the camera named them, else the
 * sharpest part of the frame.
 *
 * Not asked of cars the judge has looked at: there the ranking leans on the
 * judge, and where the two parted (14 bursts of 3.15 and 3.13, 2026-12-12)
 * the judge's frame was the sharper or as sharp every time; the texture a
 * fence or a far car reads at the AF points is what this would defend. A
 * kept frame the judge doubts is uncertain on its own account ("soft").
 */
function disagrees(burst: Photo[], kept: Photo[]): boolean {
  const measures = measuresOf(burst);
  if (measures.includes("judge")) return false;
  const look = measures.includes("focus")
    ? (photo: Photo) => photo.score?.focus ?? 0
    : measures.includes("sharpness")
      ? (photo: Photo) => photo.score?.sharpness ?? 0
      : null;
  if (!look) return false;
  const best = Math.max(...burst.map(look));
  return kept.some((photo) => shareOfBest(look(photo), best) < DISAGREE_BELOW);
}

export interface Agreement {
  /** Clear bursts confirmed one by one in the review, each counted once. */
  decided: number;
  /** Of those, the ones confirmed exactly as proposed. */
  unchanged: number;
}

export interface Calibration {
  /** Whether the clear bursts may be confirmed together. */
  open: boolean;
  /** How many clear bursts must be reviewed one by one first. */
  need: number;
  /** The share of those confirmed without a change so far (1 before any). */
  rate: number;
}

/** Whether enough clear bursts were reviewed one by one, and confirmed unchanged often enough. */
export function calibration(done: Agreement): Calibration {
  const need = CALIBRATION_BURSTS;
  const rate = done.decided ? done.unchanged / done.decided : 1;
  return { open: done.decided >= need && rate >= CALIBRATION_RATE, need, rate };
}

export interface SweepEntry {
  /** The burst's first frame in capture order: what holds it back. */
  key: string;
  /** Every frame's id: tells the burst from itself with frames added or gone. */
  signature: string;
  size: number;
  /** The frames confirming would keep, best first. */
  kept: Photo[];
  held: boolean;
}

export interface Sweep {
  entries: SweepEntry[];
  /** Clear bursts that confirming would decide, and the ones held back for the review. */
  bursts: number;
  held: number;
  changes: MarkChange[];
  kept: number;
  rejected: number;
  rejectedBytes: number;
  /** Frames past the keep line that carry stars or a colour label: left as they are, not rejected. */
  spared: number;
}

/**
 * The clear bursts that nobody has touched yet, and the marks confirming
 * them together would store: each keeps what it preselects and rejects the
 * rest, except a frame given stars or a colour label, which is left as it
 * is (`spareHandPicked`) for the review to settle. A burst whose key is in
 * `held` stays out, for the review. Given `only`, a burst whose signature
 * is not in it is left out too: the sheet confirms the bursts it showed,
 * not ones that turned clear since. `groups` (`carGroups`) leaves out a
 * burst of several cars. The changes are one list, so one undo takes them
 * all back.
 */
export function sweep(
  photos: Photo[],
  held: Set<string>,
  only?: Set<string>,
  groups: ReadonlyMap<string, string> = new Map()
): Sweep {
  const result: Sweep = { entries: [], bursts: 0, held: 0, changes: [], kept: 0, rejected: 0, rejectedBytes: 0, spared: 0 };
  for (const burst of burstsOf(photos)) {
    if (!triage(burst, true, groups).clear) continue;
    const signature = burst.map((photo) => photo.id).join("|");
    if (only && !only.has(signature)) continue;
    const asOpened = opened(burst);
    const byId = new Map(burst.map((photo) => [photo.id, photo]));
    const order = asOpened.order.map((id) => byId.get(id)!);
    const key = burst[0].id;
    const isHeld = held.has(key);
    result.entries.push({ key, signature, size: burst.length, kept: order.slice(0, asOpened.keep), held: isHeld });
    if (isHeld) {
      result.held += 1;
      continue;
    }
    result.bursts += 1;
    const { changes, spared } = spareHandPicked(confirmBurst(order, asOpened.keep, new Map()));
    const left = new Set(spared.map((change) => change.id));
    result.changes.push(...changes);
    result.kept += asOpened.keep;
    for (const photo of order.slice(asOpened.keep)) {
      if (left.has(photo.id)) {
        result.spared += 1;
        continue;
      }
      result.rejected += 1;
      result.rejectedBytes += photo.fileSize;
    }
  }
  return result;
}

/** How many bursts would be clear if nothing were marked yet. */
export function clearBursts(photos: Photo[], groups: ReadonlyMap<string, string> = new Map()): number {
  return burstsOf(photos).filter((burst) => triage(burst, false, groups).clear).length;
}

export type SweepAction = "confirm" | "left" | "right" | "up" | "down" | "hold" | "enlarge" | "escape" | "undo";

const SWEEP_KEYS: Record<string, SweepAction> = {
  arrowleft: "left",
  arrowright: "right",
  arrowup: "up",
  arrowdown: "down",
  x: "hold",
  " ": "hold",
  z: "enlarge",
  escape: "escape"
};

/**
 * What a key does on the sheet of clear bursts, or null. Confirming every
 * burst on it takes Ctrl+Enter, as finishing and export do: a plain Enter
 * confirms one burst in the review, and after a hundred of those it must
 * not confirm thousands here. A held-down Ctrl+Enter confirms once.
 */
export function sweepAction(
  event: { key: string; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean; altKey: boolean; repeat: boolean },
  active: boolean
): SweepAction | null {
  if (!active || event.altKey) return null;
  const key = event.key.toLowerCase();
  if (event.ctrlKey || event.metaKey) {
    if (event.shiftKey) return null;
    if (key === "z") return "undo";
    return key === "enter" && !event.repeat ? "confirm" : null;
  }
  return SWEEP_KEYS[key] ?? null;
}

const REVIEWED_KEY = "framescout-sweep-reviewed";

/** The most recent reviews kept: the rate follows how the preselection does now. */
const REVIEWED_KEPT = 300;

type Reviewed = [signature: string, unchanged: 0 | 1][];

function readReviewed(storage: Pick<Storage, "getItem"> | undefined): Reviewed {
  try {
    const value = JSON.parse(storage?.getItem(REVIEWED_KEY) ?? "[]");
    if (!Array.isArray(value)) return [];
    return value.filter(
      (item): item is [string, 0 | 1] => Array.isArray(item) && typeof item[0] === "string" && (item[1] === 0 || item[1] === 1)
    );
  } catch {
    return [];
  }
}

/**
 * The clear bursts confirmed one by one so far, across every shoot, and how
 * many of them as proposed. Bursts confirmed together on the sheet are never
 * in it: only a look at one burst says whether its proposal stood.
 */
export function reviewed(storage: Pick<Storage, "getItem"> | undefined = globalThis.localStorage): Agreement {
  const items = readReviewed(storage);
  return { decided: items.length, unchanged: items.filter(([, unchanged]) => unchanged === 1).length };
}

/**
 * Counts a burst confirmed in the review towards the calibration: whether
 * it was confirmed as proposed, that is the frames the review preselected
 * when it opened the burst (`shown`) are the ones kept and no others. Only
 * a clear burst counts, and only one the detector had scored when it was
 * opened: a burst ranked by sharpness proposed something else. A burst
 * with marks counts only if it was counted before: a second look that
 * corrects it replaces what was counted, while a burst confirmed with the
 * others on the sheet, never looked at alone, stays out.
 */
export function recordReview(
  burst: Photo[],
  shown: Pick<Opened, "order" | "scored">,
  order: Photo[],
  keep: number,
  manual: Map<string, Manual>,
  storage: Pick<Storage, "getItem" | "setItem"> | undefined = globalThis.localStorage
) {
  if (burst.length === 0 || !shown.scored || !triage(burst, false).clear) return;
  const signature = `${burst[0].id}:${burst.length}`;
  const earlier = readReviewed(storage);
  if (burst.some((photo) => photo.flag !== 0) && !earlier.some(([item]) => item === signature)) return;
  const proposed = new Set(shown.order.slice(0, keepFor(burst)));
  const same = order.every((photo, rank) => (outcome(photo.id, rank, keep, manual) === "keep") === proposed.has(photo.id));
  const items = earlier.filter(([item]) => item !== signature);
  items.push([signature, same ? 1 : 0]);
  try {
    storage?.setItem(REVIEWED_KEY, JSON.stringify(items.slice(-REVIEWED_KEPT)));
  } catch {
    // Storage may be unavailable; the sheet then stays shut, which is safe.
  }
}
