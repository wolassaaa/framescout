import { describe, expect, it } from "vitest";
import type { Subject } from "../api";
import { costliest, demoSubject } from "./subject";

const subject = (losses: Record<string, number>): Subject => ({
  category: "car",
  score: 60,
  box: null,
  parts: Object.entries(losses).map(([part, lost]) => ({
    part: part as Subject["parts"][number]["part"],
    value: 0.5,
    points: 10,
    lost
  }))
});

describe("a photo's subject score", () => {
  it("names the parts that cost the most, and only those that cost something", () => {
    const parts = costliest(subject({ sharpness: 4, crisp: 21, size: 1, clear: 12 }));
    expect(parts.map((part) => part.part)).toEqual(["crisp", "clear"]);
    expect(costliest(subject({ sharpness: 2, crisp: 1 }))).toEqual([]);
  });

  it("makes up a demo score that follows sharpness and adds up from its parts", () => {
    const score = (sharpness: number) => ({ sharpness, whole: 0, verdict: "keep" as const, reasons: [] });
    expect(demoSubject({ score: null })).toBeNull();
    const soft = demoSubject({ score: score(100) })!;
    const sharp = demoSubject({ score: score(2500) })!;
    expect(sharp.score).toBe(100);
    expect(soft.score).toBeLessThan(sharp.score);
    expect(soft.score).toBe(Math.round(soft.parts.reduce((sum, part) => sum + part.points, 0)));
  });
});
