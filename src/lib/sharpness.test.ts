import { describe, expect, it } from "vitest";
import type { Photo, Score, Subject, Verdict } from "../api";
import { defaultFilters, qualityCounts, visibleItems, type Filters } from "./filters";
import { bestOfBurst, suggestions } from "./suggest";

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

/** A car the judge gives this chance of being sharp, detector score `points`. */
const car = (sharp: number, points = 90): Subject => ({ category: "car", score: points, box: null, parts: [], sharp });

describe("the best frame of a burst", () => {
  it("is the one the ranking puts first, never a frame the judge reads blurred, however much texture it has", () => {
    const photos = [
      // The most texture in the burst (a fence behind the car), and the car smeared.
      photo("busy", 0, 3, { score: score(2000), subject: car(0.2, 95) }),
      photo("sharp", 0, 3, { score: score(300), subject: car(0.8) }),
      photo("softer", 0, 3, { score: score(500), subject: car(0.7, 85) }),
      // Blurred throughout: no frame is its best.
      photo("smear1", 1, 2, { score: score(900), subject: car(0.1) }),
      photo("smear2", 1, 2, { score: score(400), subject: car(0.2) }),
      // A frame on its own has no burst to be best of.
      photo("single", 2, 1, { score: score(600), subject: car(0.9) })
    ];
    const picks = suggestions(photos);
    const best = photos.filter((item) => bestOfBurst(picks.get(item.id))).map((item) => item.id);
    expect(best).toEqual(["sharp"]);
  });

  it("is never a frame the quick pass turns down", () => {
    const photos = [photo("a", 0, 2, { score: score(10, "reject") }), photo("b", 0, 2, { score: score(8, "reject") })];
    const picks = suggestions(photos);
    expect(photos.some((item) => bestOfBurst(picks.get(item.id)))).toBe(false);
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
    // No AF point, no detector: the quick pass alone places each frame, its
    // rejects with the blurred and its doubts with the soft.
    expect(ids(photos, { order: "soft-first" })).toEqual(["kept-anyway", "blurred", "soft", "sharp", "unmeasured"]);
    expect(ids(photos, { order: "sharp-first" })).toEqual(["sharp", "soft", "blurred", "kept-anyway", "unmeasured"]);
    expect(ids(photos, {})).toEqual(["sharp", "soft", "blurred", "kept-anyway", "unmeasured"]);
  });

  it("sort by what the quick pass says of the sharpness, not by its verdict alone", () => {
    const more = [
      ...photos,
      // Questioned for its exposure only: sharp enough, it sorts with the sharp ones.
      photo("dark", 5, 1, { score: { ...score(900, "review"), reasons: ["underexposed"] } }),
      // A slow pan with nothing sharp: never suggested for rejection, but blurred all the same.
      photo("pan", 6, 1, { score: { ...score(8, "review"), reasons: ["blurry", "panning-protected"] } })
    ];
    expect(ids(more, { order: "soft-first" })).toEqual(["kept-anyway", "pan", "blurred", "soft", "sharp", "dark", "unmeasured"]);
  });
});

describe("sorting by sharpness", () => {
  it("goes by the looks: a car the judge reads blurred sorts as blurred whatever its texture; unmeasured photos last", () => {
    const photos = [
      photo("sharp", 0, 1, { score: score(300), subject: car(0.8) }),
      photo("busy-fence", 1, 1, { score: score(3000), subject: car(0.2) }),
      photo("unmeasured", 2, 1),
      photo("doubtful", 3, 1, { score: score(800), subject: car(0.45) })
    ];
    expect(ids(photos, { order: "soft-first" })).toEqual(["busy-fence", "doubtful", "sharp", "unmeasured"]);
    expect(ids(photos, { order: "sharp-first" })).toEqual(["sharp", "doubtful", "busy-fence", "unmeasured"]);
    expect(ids(photos, {})).toEqual(["sharp", "busy-fence", "unmeasured", "doubtful"]);
  });

  it("within a burst, by the judge's chance: the car it reads blurred goes last when the sharpest go first", () => {
    const photos = [
      photo("a", 0, 3, { score: score(2000), subject: car(0.2, 95) }),
      photo("b", 0, 3, { score: score(300), subject: car(0.8) }),
      photo("c", 0, 3, { score: score(500), subject: car(0.7, 85) })
    ];
    expect(ids(photos, { order: "sharp-first" })).toEqual(["b", "c", "a"]);
    expect(ids(photos, { order: "soft-first" })).toEqual(["a", "c", "b"]);
  });

  it("compares frames of different bursts on what they read, not on a share of their burst's best", () => {
    // People on a Canon, no judge: the edge measure at the AF points. The
    // first frame of each burst has its burst's best texture, but one burst
    // is sharp and the other only just.
    const face = (sharpness: number, focusEdge: number): Score => ({ ...score(sharpness), focus: sharpness, focusEdge });
    const people: Subject = { category: "people", score: 90, box: null, parts: [] };
    const photos = [
      photo("meh-1", 0, 2, { score: face(100, 2.4), subject: people }),
      photo("meh-2", 0, 2, { score: face(90, 2.3), subject: people }),
      photo("good-1", 1, 2, { score: face(1000, 6), subject: people }),
      photo("good-2", 1, 2, { score: face(800, 5), subject: people })
    ];
    expect(ids(photos, { order: "sharp-first" })).toEqual(["good-1", "good-2", "meh-1", "meh-2"]);

    // A car the judge is sure of and a face just past its soft line: each
    // read against its own look's lines, so the two compare.
    const mixed = [
      photo("face", 0, 1, { score: face(1000, 2.3), subject: people }),
      photo("car", 1, 1, { score: score(300), subject: car(0.95) })
    ];
    expect(ids(mixed, { order: "sharp-first" })).toEqual(["car", "face"]);
  });
});
