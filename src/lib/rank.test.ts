import { describe, expect, it } from "vitest";
import type { Photo, Score, Subject } from "../api";
import { focusOffSubject, measuresOf, rankBurst, shareOfBest } from "./rank";
import { triage } from "./triage";

let serial = 0;
const frame = (subjectScore: number | null, focus: number | null, sharpness = 500, extra: Partial<Score> = {}): Photo =>
  ({
    id: `r${serial++}`,
    burst: 0,
    burstSize: 3,
    flag: 0,
    rating: 0,
    color: null,
    score: { sharpness, whole: sharpness, focus, verdict: "keep", reasons: [], ...extra },
    subject:
      subjectScore === null
        ? null
        : ({ category: "car", score: subjectScore, box: [0.4, 0.4, 0.2, 0.2], parts: [] } as Subject)
  }) as unknown as Photo;

describe("ranking by the looks a burst has", () => {
  it("counts sharpness on a log scale against the burst's best", () => {
    expect(shareOfBest(800, 800)).toBe(1);
    expect(shareOfBest(100, 800)).toBe(0);
    expect(shareOfBest(400, 800)).toBeCloseTo(2 / 3);
    expect(shareOfBest(0, 800)).toBe(0);
  });

  it("uses only the looks every frame has had", () => {
    expect(measuresOf([frame(100, 300), frame(90, null)])).toEqual(["focus", "subject", "sharpness"]);
    expect(measuresOf([frame(100, null), frame(null, null)])).toEqual(["sharpness"]);
  });

  it("counts the judge when every frame is a car it has looked at", () => {
    const judged = (sharp: number, focus: number): Photo => {
      const photo = frame(100, focus);
      return { ...photo, subject: { ...photo.subject!, sharp, edge: 6 } } as Photo;
    };
    // A far car or a fence reads more texture at the AF points than a large clean car.
    const [textured, clean] = [judged(0.6, 2000), judged(0.85, 400)];
    expect(measuresOf([textured, clean])).toEqual(["judge", "focus", "subject", "sharpness"]);
    const ranking = rankBurst([textured, clean]);
    expect(ranking.value.get(clean.id)!).toBeGreaterThan(ranking.value.get(textured.id)!);
    // Half the frames are not the judge's, and the burst is ranked without it.
    expect(measuresOf([textured, frame(100, 400)])).toEqual(["focus", "subject", "sharpness"]);
    // One stray frame in a burst of cars does not take the judge away, and does not come first.
    const stray = { ...frame(100, 3000), subject: { category: "people", score: 100, box: [0.4, 0.4, 0.2, 0.2], parts: [] } };
    const cars = [judged(0.7, 500), judged(0.8, 400), judged(0.75, 450), stray as unknown as Photo];
    expect(measuresOf(cars)).toContain("judge");
    const mixed = rankBurst(cars);
    expect(mixed.value.get(cars[1].id)!).toBeGreaterThan(mixed.value.get(stray.id)!);
  });

  it("lets the focus break a tie the detector cannot", () => {
    const [soft, sharp] = [frame(100, 200), frame(100, 1600)];
    const ranking = rankBurst([soft, sharp]);
    expect(ranking.value.get(sharp.id)!).toBeGreaterThan(ranking.value.get(soft.id)!);
  });

  it("marks an AF box off the subject without scoring it down", () => {
    const off = frame(100, 1600, 500, { focusBox: [0.0, 0.0, 0.1, 0.1] });
    const on = frame(100, 1600, 500, { focusBox: [0.45, 0.45, 0.05, 0.05] });
    expect(focusOffSubject(off)).toBe(true);
    expect(focusOffSubject(on)).toBe(false);
    const ranking = rankBurst([off, on]);
    expect(ranking.off.has(off.id)).toBe(true);
    expect(ranking.value.get(on.id)).toBe(ranking.value.get(off.id));
  });

  it("an AF box just past the edge of the subject's box still counts as on it", () => {
    expect(focusOffSubject(frame(100, 100, 500, { focusBox: [0.61, 0.5, 0.01, 0.01] }))).toBe(false);
  });
});

describe("the looks back each other up in triage", () => {
  it("a kept frame far softer at the AF points than the best makes it uncertain", () => {
    // The detector's score keeps "weak" at the AF points out of first place only if the
    // others outscore it elsewhere: the sharpest at the AF points is unusable (50).
    const burst = [frame(50, 3000), frame(100, 200), frame(100, 150)];
    expect(triage(burst)).toEqual({ clear: false, why: "disagree" });
  });

  it("does not hold more texture at the AF points against a car the judge is sure of", () => {
    const judged = (sharp: number, focus: number): Photo => {
      const photo = frame(100, focus);
      return { ...photo, subject: { ...photo.subject!, sharp, edge: 6 } } as Photo;
    };
    const burst = [judged(0.6, 3000), judged(0.85, 300), judged(0.58, 2800)];
    expect(triage(burst)).toEqual({ clear: true });
  });

  it("looks that agree leave the burst clear", () => {
    const burst = [frame(100, 1600), frame(100, 1500), frame(95, 200)];
    expect(triage(burst)).toEqual({ clear: true });
  });
});
