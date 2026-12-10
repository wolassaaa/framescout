import type { Photo } from "../api";
import { burstsOf, confirmBurst, decided, defaultKeep, opened } from "./burstReview";
import type { MarkChange } from "./marks";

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

export type Doubt = "unscored" | "noSubject" | "weak" | "mixed" | "otherSubject" | "touched";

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
  const order = opened(burst).order.map((id) => byId.get(id)!);
  const keep = defaultKeep(burst.length);
  const kept = order.slice(0, keep);
  const category = kept[0].subject!.category;
  if (!SUBJECTS.has(category)) return { clear: false, why: "noSubject" };
  if (kept.some((photo) => photo.subject!.score < GOOD_SCORE)) return { clear: false, why: "weak" };
  if (kept.some((photo) => photo.subject!.category !== category)) return { clear: false, why: "mixed" };
  const other = order
    .slice(keep)
    .some(({ subject }) => subject!.category !== category && SUBJECTS.has(subject!.category) && subject!.score >= GOOD_SCORE);
  if (other) return { clear: false, why: "otherSubject" };
  return { clear: true };
}

export interface Agreement {
  /** Bursts that would be clear and have every frame decided. */
  decided: number;
  /** Of those, the ones decided exactly as proposed. */
  unchanged: number;
}

/** How often the proposal for a clear burst was confirmed as it stood. */
export function agreement(photos: Photo[]): Agreement {
  let count = 0;
  let unchanged = 0;
  for (const burst of burstsOf(photos)) {
    if (!decided(burst) || !triage(burst, false).clear) continue;
    count += 1;
    const asOpened = opened(burst);
    const byId = new Map(burst.map((photo) => [photo.id, photo]));
    const order = asOpened.order.map((id) => byId.get(id)!);
    if (confirmBurst(order, asOpened.keep, new Map()).length === 0) unchanged += 1;
  }
  return { decided: count, unchanged };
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
export function calibration(done: Agreement, clearBursts: number): Calibration {
  const need = Math.max(1, Math.min(CALIBRATION_BURSTS, Math.ceil(clearBursts / 2)));
  const rate = done.decided ? done.unchanged / done.decided : 1;
  return { open: done.decided >= need && rate >= CALIBRATION_RATE, need, rate };
}

export interface SweepEntry {
  /** The burst's first frame in capture order: what holds it back. */
  key: string;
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
 * rest. A burst whose key is in `held` stays out, for the review. The
 * changes are one list, so one undo takes them all back.
 */
export function sweep(photos: Photo[], held: Set<string>): Sweep {
  const result: Sweep = { entries: [], bursts: 0, held: 0, changes: [], kept: 0, rejected: 0, rejectedBytes: 0 };
  for (const burst of burstsOf(photos)) {
    if (!triage(burst).clear) continue;
    const asOpened = opened(burst);
    const byId = new Map(burst.map((photo) => [photo.id, photo]));
    const order = asOpened.order.map((id) => byId.get(id)!);
    const key = burst[0].id;
    const isHeld = held.has(key);
    result.entries.push({ key, size: burst.length, kept: order.slice(0, asOpened.keep), held: isHeld });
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

const CALIBRATED_KEY = "framescout-sweep-calibrated";

/**
 * The calibration that opened the sheet once, in any shoot: one pass is
 * enough to trust the preselection across the library. Null until then.
 */
export function storedCalibration(storage: Pick<Storage, "getItem"> | undefined = globalThis.localStorage): Agreement | null {
  try {
    const value = JSON.parse(storage?.getItem(CALIBRATED_KEY) ?? "null");
    const decided = Number(value?.decided);
    const unchanged = Number(value?.unchanged);
    if (!Number.isInteger(decided) || !Number.isInteger(unchanged) || decided < 1 || unchanged > decided) return null;
    return { decided, unchanged };
  } catch {
    return null;
  }
}

/** Keeps a calibration that passed; one that did not is not kept. */
export function storeCalibration(done: Agreement, storage: Pick<Storage, "setItem"> | undefined = globalThis.localStorage) {
  if (!calibration(done, Infinity).open) return;
  try {
    storage?.setItem(CALIBRATED_KEY, JSON.stringify(done));
  } catch {
    // Storage may be unavailable; the sheet stays open for this shoot.
  }
}
