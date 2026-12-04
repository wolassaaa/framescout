import { describe, expect, it } from "vitest";
import type { Photo, Score, Verdict } from "../api";
import { defaultFilters, qualityCounts, visibleItems, type Filters } from "./filters";
import { shareOfBest, sharpestInBursts } from "./sharpness";

const score = (sharpness: number, verdict: Verdict = "keep"): Score => ({
  sharpness,
  whole: sharpness / 3,
  verdict,
  reasons: verdict === "reject" ? ["blurry"] : verdict === "review" ? ["soft"] : []
});

const photo = (id: string, burst: number, burstSize: number, patch: Partial<Photo> = {}): Photo => ({
  id,
  shootId: "s",
  fileName: `${id}.JPG`,
  jpegPath: `/p/${id}.JPG`,
  rawPath: null,
  fileSize: 1,
  thumbPath: "",
  previewPath: "",
  thumbReady: true,
  flag: 0,
  rating: 0,
  color: null,
  burst,
  burstSize,
  capturedAt: null,
  camera: "R5",
  lens: null,
  focalLength: null,
  exposureTime: null,
  aperture: null,
  iso: null,
  width: null,
  height: null,
  orientation: 1,
  score: null,
  ...patch
});

const ids = (photos: Photo[], filters: Partial<Filters>) =>
  visibleItems(photos, { ...defaultFilters, ...filters }).map((item) => item.photo.id);

describe("the sharpest frame of a burst", () => {
  it("is the sharpest measured frame nobody turned down", () => {
    const photos = [
      photo("a", 0, 4, { score: score(300) }),
      photo("b", 0, 4, { score: score(900), flag: -1 }),
      photo("c", 0, 4, { score: score(500) }),
      photo("d", 0, 4),
      photo("single", 1, 1, { score: score(2000) })
    ];
    const best = sharpestInBursts(photos);
    expect(best.get(0)).toEqual({ id: "c", sharpness: 500 });
    // A frame on its own has no burst to win.
    expect(best.has(1)).toBe(false);
    expect(shareOfBest(photos[0], best.get(0))).toBe(60);
    expect(shareOfBest(photos[3], best.get(0))).toBeNull();
  });

  it("is never a frame the quick pass suggests rejecting", () => {
    const photos = [photo("a", 0, 2, { score: score(10, "reject") }), photo("b", 0, 2, { score: score(8, "reject") })];
    expect(sharpestInBursts(photos).size).toBe(0);
  });

  it("covers its stack unless the person has chosen another frame", () => {
    const photos = [
      photo("a", 0, 3, { score: score(100) }),
      photo("b", 0, 3, { score: score(700) }),
      photo("c", 0, 3, { score: score(400) })
    ];
    expect(ids(photos, { stack: true })).toEqual(["b"]);
    photos[2] = { ...photos[2], rating: 3 };
    expect(ids(photos, { stack: true })).toEqual(["c"]);
    photos[0] = { ...photos[0], flag: 1 };
    expect(ids(photos, { stack: true })).toEqual(["a"]);
  });
});

describe("quick-pass filters", () => {
  const photos = [
    photo("sharp", 0, 1, { score: score(600) }),
    photo("soft", 1, 1, { score: score(40, "review") }),
    photo("blurred", 2, 1, { score: score(9, "reject") }),
    photo("kept-anyway", 3, 1, { score: score(7, "reject"), flag: 1 }),
    photo("unmeasured", 4, 1)
  ];

  it("hide or show what the quick pass questions", () => {
    expect(ids(photos, { quality: "hide-reject" })).toEqual(["sharp", "soft", "kept-anyway", "unmeasured"]);
    expect(ids(photos, { quality: "review" })).toEqual(["soft", "blurred"]);
    expect(ids(photos, { quality: "reject" })).toEqual(["blurred"]);
  });

  it("count suggestions only among photos not kept by hand", () => {
    expect(qualityCounts(photos)).toEqual({ measured: 4, review: 1, reject: 1 });
  });

  it("sort by sharpness either way, unmeasured photos last", () => {
    expect(ids(photos, { order: "soft-first" })).toEqual(["kept-anyway", "blurred", "soft", "sharp", "unmeasured"]);
    expect(ids(photos, { order: "sharp-first" })).toEqual(["sharp", "soft", "blurred", "kept-anyway", "unmeasured"]);
    expect(ids(photos, {})).toEqual(["sharp", "soft", "blurred", "kept-anyway", "unmeasured"]);
  });
});
