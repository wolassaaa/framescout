/**
 * Flip timing: how long a frame takes to appear after the key that asked for it.
 * The roadmap's S3 target is 95% of flips within `TARGET_MS`.
 *
 * Times are kept as a histogram of whole milliseconds, so the log stays small
 * however long the session and can be stored between runs.
 */
export const TARGET_MS = 50;

/** One bucket per millisecond; the last one holds every slower flip. */
const BUCKETS = 1000;

export interface FlipLog {
  /** `counts[n]`: flips that took `n` ms, rounded up. */
  counts: number[];
  /** Flips that showed the small stand-in first because the preview was not ready. */
  standins: number;
  /** Flips the next key overtook before the preview was shown. They have no time. */
  overtaken: number;
  slowest: number;
}

export interface FlipSummary {
  shown: number;
  median: number;
  p95: number;
  slowest: number;
  /** Share of shown flips within `TARGET_MS`, 0–1. */
  withinTarget: number;
  standins: number;
  overtaken: number;
}

export function emptyFlipLog(): FlipLog {
  return { counts: new Array<number>(BUCKETS + 1).fill(0), standins: 0, overtaken: 0, slowest: 0 };
}

/** Adds one flip. Rounds up, so a flip is never reported faster than it was. */
export function recordFlip(log: FlipLog, ms: number, standin: boolean): void {
  if (!Number.isFinite(ms) || ms < 0) return;
  const whole = Math.ceil(ms);
  log.counts[Math.min(whole, BUCKETS)] += 1;
  log.slowest = Math.max(log.slowest, whole);
  if (standin) log.standins += 1;
}

export function recordOvertaken(log: FlipLog): void {
  log.overtaken += 1;
}

/** The smallest time that at least `share` of the flips were within. */
function percentile(log: FlipLog, shown: number, share: number): number {
  const rank = Math.max(1, Math.ceil(shown * share));
  let seen = 0;
  for (let ms = 0; ms < BUCKETS; ms += 1) {
    seen += log.counts[ms];
    if (seen >= rank) return ms;
  }
  return log.slowest;
}

export function summarize(log: FlipLog): FlipSummary | null {
  const shown = log.counts.reduce((total, count) => total + count, 0);
  if (shown === 0 && log.overtaken === 0) return null;
  if (shown === 0) {
    return { shown, median: 0, p95: 0, slowest: 0, withinTarget: 0, standins: 0, overtaken: log.overtaken };
  }
  const within = log.counts.slice(0, TARGET_MS + 1).reduce((total, count) => total + count, 0);
  return {
    shown,
    median: percentile(log, shown, 0.5),
    p95: percentile(log, shown, 0.95),
    slowest: log.slowest,
    withinTarget: within / shown,
    standins: log.standins,
    overtaken: log.overtaken
  };
}

const isCount = (value: unknown): value is number => typeof value === "number" && Number.isInteger(value) && value >= 0;

/** Reads a stored log; anything missing or damaged starts a new one. */
export function parseFlipLog(text: string | null): FlipLog {
  try {
    const stored = JSON.parse(text ?? "") as Partial<FlipLog> | null;
    if (
      stored &&
      Array.isArray(stored.counts) &&
      stored.counts.length === BUCKETS + 1 &&
      stored.counts.every(isCount) &&
      isCount(stored.standins) &&
      isCount(stored.overtaken) &&
      isCount(stored.slowest)
    ) {
      return { counts: stored.counts, standins: stored.standins, overtaken: stored.overtaken, slowest: stored.slowest };
    }
  } catch {
    // Not JSON: fall through to a new log.
  }
  return emptyFlipLog();
}

export interface FlipTracker {
  /** A key at time `at` asked for this frame. */
  arm(id: string, at: number): void;
  /**
   * An image of this photo was drawn at `at`: its preview, or the small
   * stand-in for it. True when that ended a timed flip.
   */
  drawn(id: string, at: number, standin: boolean): boolean;
  /** The loupe was left: nothing that was asked for is still coming. */
  drop(): void;
}

/**
 * Pairs each key with the frame it asked for. A flip ends when the preview is
 * drawn: the small stand-in shown while a preview is being made is on screen
 * sooner, but a photo cannot be judged from it, so it only marks the flip.
 *
 * Frames are drawn in the order they were asked for, so once anything of one
 * is drawn, a frame asked for before it and not finished was skipped: the
 * photographer moved on before its preview appeared.
 */
export function flipTracker(log: () => FlipLog): FlipTracker {
  /** Insertion order is the order the keys were pressed. */
  const asked = new Map<string, { at: number; standin: boolean }>();

  return {
    arm(id, at) {
      asked.delete(id);
      asked.set(id, { at, standin: false });
    },
    drawn(id, at, standin) {
      const flip = asked.get(id);
      if (!flip) return false;
      for (const earlier of asked.keys()) {
        if (earlier === id) break;
        asked.delete(earlier);
        recordOvertaken(log());
      }
      if (standin) {
        flip.standin = true;
        return false;
      }
      asked.delete(id);
      recordFlip(log(), at - flip.at, flip.standin);
      return true;
    },
    drop: () => asked.clear()
  };
}

/** Marks an image so the browser reports when it was first drawn (Element Timing). */
export const flipMark = (photoId: string, standin: boolean) => `${standin ? "standin" : "preview"}:${photoId}`;

export function parseFlipMark(mark: string): { photoId: string; standin: boolean } | null {
  const [kind, photoId] = [mark.slice(0, mark.indexOf(":")), mark.slice(mark.indexOf(":") + 1)];
  if ((kind !== "standin" && kind !== "preview") || !photoId) return null;
  return { photoId, standin: kind === "standin" };
}
