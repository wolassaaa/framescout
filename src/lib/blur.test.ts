import { describe, expect, it } from "vitest";
import type { Photo, Score, Subject } from "../api";
import { keepFor, opened } from "./burstReview";
import { matches, defaultFilters } from "./filters";
import { EDGE_LINES, JUDGE_LINES, howSharp, sharpLooks, worstLook } from "./rank";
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
    expect(howSharp(frame(100, car.blurred - 0.1))).toBe("blurred");
    expect(howSharp(frame(100, car.soft - 0.1))).toBe("soft");
    expect(howSharp(frame(100, car.soft))).toBe("sharp");
    expect(howSharp(frame(100, null))).toBe(null);
    const face = (edge: number) => ({ ...frame(100, edge), subject: { category: "people", score: 95 } }) as Photo;
    expect(howSharp(face(other.blurred - 0.1))).toBe("blurred");
    expect(howSharp(face(car.blurred))).toBe("sharp");
    // Nothing detected yet: the lower lines, so nothing is called blurred too soon.
    expect(howSharp({ ...frame(100, 2.0), subject: null } as Photo)).toBe("soft");
  });

  it("calls a car blurred when the car is, however sharp it reads where the camera focused", () => {
    const car = (subject: Partial<Subject>, edge: number | null = 6): Photo => {
      const photo = frame(100, edge);
      return { ...photo, subject: { ...photo.subject!, ...subject } } as Photo;
    };
    // A fence the camera focused on: sharp wire at the points and over the car, and the judge sees the car.
    const fenced = car({ sharp: JUDGE_LINES.blurred - 0.01, edge: 7 });
    expect(howSharp(fenced)).toBe("blurred");
    expect(worstLook(fenced)!.look).toBe("judge");
    // A slight smear the judge lets through: the edge measure over the car reads it.
    const smeared = car({ sharp: 0.6, edge: EDGE_LINES.car.blurred - 0.1 });
    expect(howSharp(smeared)).toBe("blurred");
    expect(worstLook(smeared)!.look).toBe("body");
    expect(howSharp(car({ sharp: JUDGE_LINES.soft - 0.01, edge: 7 }))).toBe("soft");
    expect(howSharp(car({ sharp: 0.6, edge: 5 }))).toBe("sharp");
    // The camera's points off the car: what they read does not count against a sharp car...
    const off = { score: { focusBox: [0.05, 0.05, 0.02, 0.02] } };
    const missed = car({ sharp: 0.6, edge: 5 }, 0.5);
    const elsewhere = { ...missed, score: { ...missed.score!, ...off.score } } as Photo;
    expect(howSharp(elsewhere)).toBe("sharp");
    expect(sharpLooks(elsewhere).map((look) => look.look)).toEqual(["judge", "body"]);
    // Points that only brush the car read the track or the fence beside it, so they do not count either.
    const brushing = { ...missed, score: { ...missed.score!, focusBox: [0.55, 0.3, 0.4, 0.4] } } as Photo;
    expect(howSharp(brushing)).toBe("sharp");
    // Mostly on the car, they do.
    const onIt = { ...missed, score: { ...missed.score!, focusBox: [0.45, 0.45, 0.2, 0.1] } } as Photo;
    expect(howSharp(onIt)).toBe("blurred");
    expect(worstLook(onIt)!.look).toBe("focus");
    // ...but they are all there is until the car has been looked at.
    const unseen = { ...elsewhere, subject: { ...elsewhere.subject!, sharp: null, edge: null } } as Photo;
    expect(howSharp(unseen)).toBe("blurred");
    // The judge's captions and the car's lines are about cars: people are read at the points only.
    const face = { ...car({ sharp: 0.1, edge: 1 }), subject: { category: "people", score: 90, sharp: 0.1, edge: 1 } };
    expect(howSharp(face as Photo)).toBe("sharp");
  });

  it("ranks a frame the judge cannot tell below one it is sure of", () => {
    const car = (sharp: number, focus: number): Photo => {
      const photo = frame(focus, 6);
      return { ...photo, subject: { ...photo.subject!, sharp, edge: 6 } } as Photo;
    };
    // A fence the camera focused on reads the most texture; the judge is unsure of it.
    const fenced = car(JUDGE_LINES.soft - 0.05, 2000);
    const sure = car(JUDGE_LINES.soft + 0.1, 400);
    const burst = [fenced, sure];
    expect(opened(burst).order).toEqual([sure.id, fenced.id]);
    const picks = suggestions(burst);
    expect(picks.get(sure.id)!.pick).toBe("best");
    expect(picks.get(fenced.id)!.by).toBe("judge");
    // With no frame it is sure of, the doubtful one is still the best there is,
    // and is counted and filtered as a keep to look at.
    const doubted = [fenced, car(0.1, 400)];
    expect(opened(doubted).order[0]).toBe(fenced.id);
    const doubt = suggestions(doubted);
    expect(doubt.get(fenced.id)).toMatchObject({ pick: "best", sharp: "soft" });
    expect(pickCounts(doubted, doubt).unsure).toBe(1);
    expect(pickCounts(burst, picks).unsure).toBe(0);
    const unsure = { ...defaultFilters, pick: "unsure" as const };
    expect(doubted.filter((photo) => matches(photo, unsure, doubt))).toEqual([fenced]);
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
      spare: 0,
      drop: 2,
      blurred: 2,
      unsure: 0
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
