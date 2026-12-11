import { describe, expect, it } from "vitest";
import type { Photo, Score, Subject } from "../api";
import { keepFor, opened } from "./burstReview";
import { matches, defaultFilters } from "./filters";
import { EDGE_LINES, sharpAtFocus } from "./rank";
import { pickCounts, suggestions } from "./suggest";
import { triage } from "./triage";

let serial = 0;
/** A car frame with `focus` at the AF points and `edge` its texture-free sharpness there. */
const frame = (focus: number, edge: number | null, subjectScore = 95): Photo =>
  ({
    id: `b${serial++}`,
    burst: 0,
    burstSize: 3,
    flag: 0,
    rating: 0,
    color: null,
    score: {
      sharpness: 500,
      whole: 500,
      focus,
      focusEdge: edge,
      verdict: "keep",
      reasons: []
    } as Score,
    subject: {
      category: "car",
      score: subjectScore,
      box: [0.4, 0.4, 0.2, 0.2],
      parts: []
    } as Subject
  }) as unknown as Photo;

describe("blur where the camera focused", () => {
  it("reads the edge measure as blurred, soft or sharp, a car on its own lines", () => {
    const { car, other } = EDGE_LINES;
    expect(sharpAtFocus(frame(100, car.blurred - 0.1))).toBe("blurred");
    expect(sharpAtFocus(frame(100, car.soft - 0.1))).toBe("soft");
    expect(sharpAtFocus(frame(100, car.soft))).toBe("sharp");
    expect(sharpAtFocus(frame(100, null))).toBe(null);
    const face = (edge: number) => ({ ...frame(100, edge), subject: { category: "people", score: 95 } }) as Photo;
    expect(sharpAtFocus(face(other.blurred - 0.1))).toBe("blurred");
    expect(sharpAtFocus(face(car.blurred))).toBe("sharp");
    // Nothing detected yet: the lower lines, so nothing is called blurred too soon.
    expect(sharpAtFocus({ ...frame(100, 2.0), subject: null } as Photo)).toBe("soft");
  });

  it("ranks a blurred frame last even when its texture scores highest", () => {
    // Lettering on a smeared car: the highest Laplacian variance, but blurred.
    const smeared = frame(2000, 1.0);
    const sharp = frame(300, 5.0);
    const plain = frame(200, 3.5);
    expect(opened([smeared, sharp, plain]).order).toEqual([sharp.id, plain.id, smeared.id]);
  });

  it("tags a blurred frame to drop, even the best of its burst", () => {
    const burst = [frame(2000, 1.0), frame(1500, 1.2)];
    const picks = suggestions(burst);
    expect(burst.map((photo) => picks.get(photo.id)!.pick)).toEqual(["drop", "drop"]);
    expect(pickCounts(burst, picks)).toEqual({
      best: 0,
      second: 0,
      drop: 2,
      blurred: 2
    });
    const filters = { ...defaultFilters, pick: "blurred" as const };
    expect(burst.every((photo) => matches(photo, filters, picks))).toBe(true);
  });

  it("keeps no blurred frame, and a burst blurred throughout is uncertain", () => {
    expect(keepFor([frame(100, 1.0), frame(100, 1.1)])).toBe(0);
    expect(keepFor([frame(100, 1.0), frame(100, 4.0)])).toBe(1);
    expect(triage([frame(100, 1.0), frame(100, 1.1)])).toEqual({
      clear: false,
      why: "allBlurred"
    });
  });

  it("a soft kept frame makes the burst uncertain", () => {
    expect(triage([frame(500, 2.0), frame(100, 3.0)])).toEqual({
      clear: false,
      why: "soft"
    });
  });

  it("a frame kept by hand is not counted as blurred to drop", () => {
    const kept = { ...frame(100, 1.0), flag: 1 } as Photo;
    expect(pickCounts([kept], suggestions([kept])).blurred).toBe(0);
  });
});
