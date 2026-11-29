import { describe, expect, it } from "vitest";
import {
  emptyFlipLog,
  flipMark,
  flipTracker,
  parseFlipLog,
  parseFlipMark,
  recordFlip,
  recordOvertaken,
  summarize,
  TARGET_MS,
  type FlipLog
} from "./timing";

function logOf(samples: number[]) {
  const log = emptyFlipLog();
  samples.forEach((ms) => recordFlip(log, ms, false));
  return log;
}

describe("flip timing", () => {
  it("has nothing to report before the first flip", () => {
    expect(summarize(emptyFlipLog())).toBeNull();
  });

  it("reports the median and the 95th percentile by nearest rank", () => {
    // 1…100 ms: half of the flips took 50 ms or less, 95 of them 95 ms or less.
    const summary = summarize(logOf(Array.from({ length: 100 }, (_, index) => index + 1)));
    expect(summary).toMatchObject({ shown: 100, median: 50, p95: 95, slowest: 100 });
    expect(summary?.withinTarget).toBeCloseTo(TARGET_MS / 100);
  });

  it("meets the target only when 95% of flips are within it", () => {
    const passing = summarize(logOf([...Array(95).fill(20), ...Array(5).fill(400)]));
    expect(passing?.p95).toBe(20);
    expect(passing?.withinTarget).toBeCloseTo(0.95);

    const failing = summarize(logOf([...Array(94).fill(20), ...Array(6).fill(400)]));
    expect(failing?.p95).toBe(400);
    expect(failing?.withinTarget).toBeCloseTo(0.94);
  });

  it("rounds up, so a flip is never reported faster than it was", () => {
    const summary = summarize(logOf([50.01]));
    expect(summary).toMatchObject({ median: 51, p95: 51, slowest: 51, withinTarget: 0 });
    expect(summarize(logOf([50]))?.withinTarget).toBe(1);
  });

  it("keeps very slow flips as slow, with the real worst case", () => {
    const summary = summarize(logOf([10, 10, 10, 9000]));
    expect(summary?.slowest).toBe(9000);
    expect(summary?.p95).toBeGreaterThan(TARGET_MS);
    expect(summary?.withinTarget).toBeCloseTo(0.75);
  });

  it("ignores readings that are not a duration", () => {
    const log = logOf([12]);
    recordFlip(log, Number.NaN, false);
    recordFlip(log, -3, false);
    recordFlip(log, Number.POSITIVE_INFINITY, false);
    expect(summarize(log)?.shown).toBe(1);
  });

  it("counts stand-ins and overtaken flips apart from the times", () => {
    const log = emptyFlipLog();
    recordFlip(log, 8, false);
    recordFlip(log, 30, true);
    recordOvertaken(log);
    recordOvertaken(log);
    expect(summarize(log)).toMatchObject({ shown: 2, standins: 1, overtaken: 2 });
  });

  it("reports overtaken flips even when none was shown", () => {
    const log = emptyFlipLog();
    recordOvertaken(log);
    expect(summarize(log)).toMatchObject({ shown: 0, overtaken: 1, p95: 0, withinTarget: 0 });
  });

  it("survives being stored and read back", () => {
    const log = logOf([5, 20, 700]);
    recordFlip(log, 40, true);
    recordOvertaken(log);
    expect(summarize(parseFlipLog(JSON.stringify(log)))).toEqual(summarize(log));
  });

  it("starts over when the stored log is missing or damaged", () => {
    for (const text of [null, "", "not json", "{}", '{"counts":[1,2]}', '{"counts":"x","standins":0}', "[1,2,3]"]) {
      expect(summarize(parseFlipLog(text))).toBeNull();
    }
    const tampered = JSON.stringify({ ...logOf([5]), counts: emptyFlipLog().counts.map(() => -1) });
    expect(summarize(parseFlipLog(tampered))).toBeNull();
  });
});

describe("flipTracker", () => {
  function tracked() {
    const log: FlipLog = emptyFlipLog();
    return { log, tracker: flipTracker(() => log) };
  }

  it("times a flip from the key to the frame being drawn", () => {
    const { log, tracker } = tracked();
    tracker.arm("b", 1000);
    expect(tracker.drawn("b", 1021.5, false)).toBe(true);
    expect(summarize(log)).toMatchObject({ shown: 1, median: 22, overtaken: 0 });
  });

  it("ignores frames no key asked for", () => {
    const { log, tracker } = tracked();
    expect(tracker.drawn("a", 500, false)).toBe(false);
    expect(tracker.drawn("a", 600, true)).toBe(false);
    expect(summarize(log)).toBeNull();
  });

  it("ends a flip at the real preview, not at the small stand-in shown first", () => {
    const { log, tracker } = tracked();
    tracker.arm("b", 1000);
    // The stand-in is on screen after 30 ms, but the photo cannot be judged yet.
    expect(tracker.drawn("b", 1030, true)).toBe(false);
    expect(summarize(log)).toBeNull();
    expect(tracker.drawn("b", 1300, false)).toBe(true);
    expect(summarize(log)).toMatchObject({ shown: 1, median: 300, standins: 1, withinTarget: 0 });
  });

  it("counts a frame left while only its stand-in was up as overtaken", () => {
    const { log, tracker } = tracked();
    tracker.arm("b", 1000);
    tracker.drawn("b", 1030, true);
    tracker.arm("c", 1100);
    tracker.drawn("c", 1120, false);
    expect(summarize(log)).toMatchObject({ shown: 1, median: 20, standins: 0, overtaken: 1 });
  });

  it("knows a frame was skipped as soon as the stand-in of a later one is drawn", () => {
    const { log, tracker } = tracked();
    tracker.arm("b", 1000);
    tracker.arm("c", 1033);
    tracker.drawn("c", 1050, true);
    expect(summarize(log)).toMatchObject({ shown: 0, overtaken: 1 });
    tracker.drawn("c", 1200, false);
    expect(summarize(log)).toMatchObject({ shown: 1, median: 167, standins: 1, overtaken: 1 });
  });

  it("still times a frame drawn after the next key was pressed", () => {
    const { log, tracker } = tracked();
    tracker.arm("b", 1000);
    tracker.arm("c", 1033);
    tracker.drawn("b", 1040, false);
    tracker.drawn("c", 1060, false);
    expect(summarize(log)).toMatchObject({ shown: 2, median: 27, slowest: 40, overtaken: 0 });
  });

  it("counts a frame that was skipped on the way as overtaken", () => {
    const { log, tracker } = tracked();
    tracker.arm("b", 1000);
    tracker.arm("c", 1033);
    tracker.arm("d", 1066);
    tracker.drawn("d", 1090, false);
    expect(summarize(log)).toMatchObject({ shown: 1, median: 24, overtaken: 2 });
    // Nothing is left waiting: a late report for a skipped frame changes nothing.
    expect(tracker.drawn("b", 1100, false)).toBe(false);
    expect(summarize(log)).toMatchObject({ shown: 1, overtaken: 2 });
  });

  it("times a frame from the latest key that asked for it", () => {
    const { log, tracker } = tracked();
    tracker.arm("b", 1000);
    tracker.arm("a", 1100);
    tracker.arm("b", 1200);
    tracker.drawn("b", 1215, false);
    expect(summarize(log)).toMatchObject({ shown: 1, median: 15, overtaken: 1 });
  });

  it("forgets what was asked for when the loupe is left", () => {
    const { log, tracker } = tracked();
    tracker.arm("b", 1000);
    tracker.drop();
    expect(tracker.drawn("b", 5000, false)).toBe(false);
    expect(summarize(log)).toBeNull();
  });

  it("writes to whichever log is current, so a reset takes effect at once", () => {
    let log = emptyFlipLog();
    const tracker = flipTracker(() => log);
    tracker.arm("b", 0);
    tracker.drawn("b", 10, false);
    log = emptyFlipLog();
    tracker.arm("c", 100);
    tracker.drawn("c", 120, false);
    expect(summarize(log)).toMatchObject({ shown: 1, median: 20 });
  });
});

describe("flipMark", () => {
  it("round-trips a photo id, whatever characters it holds", () => {
    expect(parseFlipMark(flipMark("a1b2", false))).toEqual({ photoId: "a1b2", standin: false });
    expect(parseFlipMark(flipMark("shoot:7/IMG 1", true))).toEqual({ photoId: "shoot:7/IMG 1", standin: true });
  });

  it("rejects marks that are not ours", () => {
    for (const mark of ["", "hero", "preview:", ":abc", "thumb:abc"]) expect(parseFlipMark(mark)).toBeNull();
  });
});
