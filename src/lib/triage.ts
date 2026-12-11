import type { Photo } from "../api";
import { burstsOf, confirmBurst, keepFor, opened, outcome, type Manual, type Opened } from "./burstReview";
import type { MarkChange } from "./marks";
import { measuresOf, shareOfBest, howSharp } from "./rank";

/**
 * Exception review: bursts whose proposal is safe to take as it stands are
 * confirmed together after one look at what they keep; only the others are
 * reviewed burst by burst.
 *
 * The detector's scores bunch up near the top (on the G:\f1 library half
 * the frames score 95 or more, and half the bursts tie at the keep line),
 * so a burst cannot be called clear by how far its best frame leads. It is
 * clear when the frames it keeps are good pictures of one subject: the
 * frames it rejects score no higher, so at worst a near-twin goes.
 */

/** A kept frame under this score makes its burst uncertain. */
export const GOOD_SCORE = 80;

/** Bursts reviewed one by one before the clear ones may be confirmed together. */
export const CALIBRATION_BURSTS = 100;

/** The share of those that must have been confirmed without a change. */
export const CALIBRATION_RATE = 0.8;

export type Doubt =
  | "unscored"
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
 * Whether a burst's proposal can be confirmed with the clear ones, or why
 * not. `marks` false judges the burst as if nothing were marked yet.
 */
export function triage(burst: Photo[], marks = true): Triage {
  if (burst.length === 0 || !burst.every((photo) => photo.subject)) return { clear: false, why: "unscored" };
  if (marks && burst.some((photo) => photo.flag !== 0)) return { clear: false, why: "touched" };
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
}

/**
 * The clear bursts that nobody has touched yet, and the marks confirming
 * them together would store: each keeps what it preselects and rejects the
 * rest. A burst whose key is in `held` stays out, for the review. Given
 * `only`, a burst whose signature is not in it is left out too: the sheet
 * confirms the bursts it showed, not ones that turned clear since. The
 * changes are one list, so one undo takes them all back.
 */
export function sweep(photos: Photo[], held: Set<string>, only?: Set<string>): Sweep {
  const result: Sweep = { entries: [], bursts: 0, held: 0, changes: [], kept: 0, rejected: 0, rejectedBytes: 0 };
  for (const burst of burstsOf(photos)) {
    if (!triage(burst).clear) continue;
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
    result.changes.push(...confirmBurst(order, asOpened.keep, new Map()));
    result.kept += asOpened.keep;
    for (const photo of order.slice(asOpened.keep)) {
      result.rejected += 1;
      result.rejectedBytes += photo.fileSize;
    }
  }
  return result;
}

/** How many bursts would be clear if nothing were marked yet. */
export function clearBursts(photos: Photo[]): number {
  return burstsOf(photos).filter((burst) => triage(burst, false).clear).length;
}

export type SweepAction = "confirm" | "left" | "right" | "up" | "down" | "hold" | "enlarge" | "escape" | "undo";

const SWEEP_KEYS: Record<string, SweepAction> = {
  enter: "confirm",
  arrowleft: "left",
  arrowright: "right",
  arrowup: "up",
  arrowdown: "down",
  x: "hold",
  " ": "hold",
  z: "enlarge",
  escape: "escape"
};

/** What a key does on the sheet of clear bursts, or null. A held-down Enter confirms once. */
export function sweepAction(
  event: { key: string; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean; altKey: boolean; repeat: boolean },
  active: boolean
): SweepAction | null {
  if (!active || event.altKey) return null;
  const key = event.key.toLowerCase();
  if (event.ctrlKey || event.metaKey) return key === "z" && !event.shiftKey ? "undo" : null;
  const action = SWEEP_KEYS[key] ?? null;
  return action === "confirm" && event.repeat ? null : action;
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
