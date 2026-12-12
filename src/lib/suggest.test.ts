import { describe, expect, it } from "vitest";
import type { Photo, Score } from "../api";
import { burstMates, burstStrip, defaultFilters, framesShown, openingFilters, visibleItems } from "./filters";
import { pickCounts, pickOf, suggestions, topFrames } from "./suggest";

let serial = 0;
const photo = (patch: Partial<Photo> = {}): Photo => ({
  id: `p${serial++}`,
  shootId: "s",
  fileName: "x.JPG",
  jpegPath: "/x.JPG",
  rawPath: null,
  fileSize: 1000,
  thumbPath: "",
  previewPath: "",
  thumbReady: true,
  flag: 0,
  rating: 0,
  color: null,
  burst: 0,
  burstSize: 1,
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
  subject: null,
  ...patch
});

const subject = (score: number) => ({ category: "car" as const, score, box: null, parts: [] });
const quick = (sharpness: number, verdict: Score["verdict"] = "keep", focus: number | null = null): Score =>
  ({ sharpness, whole: sharpness, focus, verdict, reasons: [] });

/** One burst where the detector tied every frame and the camera reported where it focused. */
const focused = (entries: Array<[score: number, focus: number | null]>) =>
  entries.map(([score, focus]) =>
    photo({ burstSize: entries.length, subject: subject(score), score: quick(500, "keep", focus) })
  );

/** One burst scored by the detector, frames in capture order. */
const burst = (scores: number[], index = 0) =>
  scores.map((score) => photo({ burst: index, burstSize: scores.length, subject: subject(score) }));

describe("suggestions", () => {
  it("tags the best frame, the others the burst keeps, and the rest to drop", () => {
    const frames = burst([70, 95, 90, 60, 85, 50, 40]);
    const picks = suggestions(frames);
    expect(frames.map((frame) => picks.get(frame.id)?.pick)).toEqual([
      "drop",
      "best",
      "second",
      "drop",
      "drop",
      "drop",
      "drop"
    ]);
    expect(picks.get(frames[2].id)).toMatchObject({ rank: 1, size: 7, measures: ["subject"] });
  });

  it("ranks by sharpness while the detector has not looked at every frame", () => {
    const frames = [
      photo({ burstSize: 2, score: quick(10), subject: subject(99) }),
      photo({ burstSize: 2, score: quick(30) })
    ];
    const picks = suggestions(frames);
    expect(picks.get(frames[1].id)).toMatchObject({ pick: "best", measures: ["sharpness"] });
    expect(picks.get(frames[0].id)?.pick).toBe("drop");
  });

  it("leaves frames with no measure untagged", () => {
    const frames = [photo({ burstSize: 2, score: quick(10) }), photo({ burstSize: 2 })];
    const picks = suggestions(frames);
    expect(picks.get(frames[0].id)?.pick).toBe("best");
    expect(picks.has(frames[1].id)).toBe(false);
  });

  it("drops a frame the quick pass turns down, even alone", () => {
    const [alone] = [photo({ score: quick(2, "reject") })];
    expect(suggestions([alone]).get(alone.id)).toMatchObject({ pick: "drop", measures: [] });
  });

  it("stops counting a frame kept by hand as one to drop", () => {
    const frames = burst([90, 80]);
    frames[1] = { ...frames[1], flag: 1 };
    const picks = suggestions(frames);
    expect(pickOf(frames[1], picks)).toBeNull();
    expect(pickCounts(frames, picks)).toEqual({ best: 1, second: 0, spare: 0, drop: 0, blurred: 0, unsure: 0 });
  });

  it("tags a sharp, good frame past the keep line as a spare, not as one to drop", () => {
    const car = (sharp: number, score = 95) =>
      photo({ burstSize: 4, subject: { ...subject(score), sharp, edge: 6 } as Photo["subject"], score: quick(500) });
    // The second is as good a picture as the best; the third the judge cannot tell; the fourth is cut by the frame.
    const frames = [car(0.8), car(0.7), car(0.4), car(0.75, 70)];
    const picks = suggestions(frames);
    expect(frames.map((frame) => picks.get(frame.id)?.pick)).toEqual(["best", "spare", "drop", "drop"]);
    expect(pickCounts(frames, picks)).toMatchObject({ best: 1, second: 0, spare: 1, drop: 2 });
    const shown = (pick: "spare" | "drop") =>
      visibleItems(frames, { ...defaultFilters, pick }).map((item) => item.photo.id);
    expect(shown("spare")).toEqual([frames[1].id]);
    expect(shown("drop")).toEqual([frames[2].id, frames[3].id]);
    // Kept by hand, it is the person's and carries no tag.
    const kept = frames.map((frame, index) => (index === 1 ? { ...frame, flag: 1 as const } : frame));
    expect(pickOf(kept[1], suggestions(kept))).toBeNull();
  });

  it("opens a shoot with each burst stacked behind the frame tagged best", () => {
    expect(openingFilters).toEqual({ ...defaultFilters, stack: true });
    const car = (sharp: number, sharpness: number, index: number) =>
      photo({ burst: index, burstSize: 2, subject: { ...subject(95), sharp, edge: 6 } as Photo["subject"], score: quick(sharpness) });
    // The first frame reads more texture; the judge is surer of the second.
    const frames = [car(0.6, 900, 0), car(0.85, 500, 0), car(0.7, 500, 1), car(0.8, 400, 1)];
    const picks = suggestions(frames);
    const items = visibleItems(frames, openingFilters, picks);
    expect(items.map((item) => [item.photo.id, item.stack])).toEqual([
      [frames[1].id, 2],
      [frames[3].id, 2]
    ]);
    expect(items.every((item) => picks.get(item.photo.id)?.pick === "best")).toBe(true);
    // Select all means every frame the stacks stand for, so a tag can be marked in one go.
    expect(framesShown(frames, openingFilters, picks)).toEqual(frames.map((frame) => frame.id));
    expect(framesShown(frames, { ...openingFilters, pick: "drop" }, picks)).toEqual([]);
    expect(framesShown(frames, { ...openingFilters, pick: "spare" }, picks)).toEqual([frames[0].id, frames[2].id]);
  });

  it("picks the best frames of the shoot, one of each burst before a spare of any", () => {
    const car = (sharp: number, index: number, size: number, patch: Partial<Photo> = {}) =>
      photo({ burst: index, burstSize: size, subject: { ...subject(95), sharp, edge: 6 } as Photo["subject"], score: quick(500), ...patch });
    // A burst of three good frames, a lone good frame, and a lone frame the judge cannot tell.
    const frames = [car(0.8, 0, 3), car(0.75, 0, 3), car(0.7, 0, 3), car(0.6, 1, 1), car(0.4, 2, 1)];
    const picks = suggestions(frames);
    const top = (count: number, from = frames) => [...topFrames(from, picks, count)];
    expect(top(1)).toEqual([frames[0].id]);
    // Another burst's best comes before the first burst's spare, however good the spare.
    expect(top(2)).toEqual([frames[0].id, frames[3].id]);
    expect(top(3)).toEqual([frames[0].id, frames[3].id, frames[4].id]);
    expect(top(4)).toEqual([frames[0].id, frames[3].id, frames[4].id, frames[1].id]);
    // A frame rejected by hand is never among them, and asking for more than there is gives what there is.
    const rejected = frames.map((frame, index) => (index === 0 ? { ...frame, flag: -1 as const } : frame));
    expect(top(1, rejected)).toEqual([frames[3].id]);
    expect(top(99)).toHaveLength(5);
    // A sharp view with nothing in it comes after a sharp car, whatever its score;
    // and of two sharp cars the one the judge is surer of comes first, however sure it is of both.
    const view = photo({ burst: 7, subject: { ...subject(100), category: "scene" } as Photo["subject"], score: { ...quick(900), focusEdge: 9 } as Score });
    const [surer, sure] = [car(0.99, 8, 1), car(0.9, 9, 1)];
    const mixed = [view, sure, surer];
    expect([...topFrames(mixed, suggestions(mixed), 3)]).toEqual([surer.id, sure.id, view.id]);
    // People read far above their lines and cars cannot: each kind is ranked among its own,
    // so the best two of two cars and two people are the best car and the best person.
    const person = (edge: number, index: number) =>
      photo({ burst: index, subject: { ...subject(100), category: "people" } as Photo["subject"], score: { ...quick(900), focusEdge: edge } as Score });
    const kinds = [person(20, 10), person(15, 11), car(0.7, 12, 1), car(0.6, 13, 1)];
    expect(new Set(topFrames(kinds, suggestions(kinds), 2))).toEqual(new Set([kinds[0].id, kinds[2].id]));
    // A car too small for the judge is sharp only where the camera focused, which may not be the car:
    // it comes after a car the judge has seen, however high its AF points read.
    const unseen = photo({ burst: 20, subject: subject(100), score: { ...quick(900), focusEdge: 9 } as Score });
    const seen = car(0.6, 21, 1);
    const cars = [unseen, seen];
    expect([...topFrames(cars, suggestions(cars), 2)]).toEqual([seen.id, unseen.id]);
    // As a filter it takes the best of what the other filters show, in capture order.
    const shown = (filters: Partial<typeof defaultFilters>) =>
      visibleItems(frames, { ...defaultFilters, ...filters }, picks).map((item) => item.photo.id);
    expect(shown({ top: 2 })).toEqual([frames[0].id, frames[3].id]);
    expect(shown({ top: 1, pick: "spare" })).toEqual([frames[1].id]);
    expect(framesShown(frames, { ...defaultFilters, top: 2 }, picks)).toEqual([frames[0].id, frames[3].id]);
  });

  it("lays a frame's burst out in the order it was taken, saying which frames the grid shows", () => {
    const lone = photo({ burst: 30 });
    const burst = [0, 1, 2, 3].map(() => photo({ burst: 31, burstSize: 4, subject: subject(90), score: quick(500) }));
    const after = photo({ burst: 32 });
    const frames = [lone, ...burst, after];
    const picks = suggestions(frames);
    // Stacked: the grid shows one cell for the burst; the strip shows all four, with their place in the shoot.
    const stacked = visibleItems(frames, { ...defaultFilters, stack: true }, picks);
    const cover = stacked.find((item) => item.photo.burst === 31)!;
    const strip = burstStrip(frames, cover.photo, stacked);
    expect(strip.map((entry) => entry.photo.id)).toEqual(burst.map((frame) => frame.id));
    expect(strip.map((entry) => entry.frame)).toEqual([1, 2, 3, 4]);
    expect(strip.map((entry) => entry.shown)).toEqual(burst.map((frame) => frame.id === cover.photo.id));
    // Unstacked, every frame is in the grid.
    const loose = visibleItems(frames, defaultFilters, picks);
    expect(burstStrip(frames, burst[2], loose).every((entry) => entry.shown)).toBe(true);
    // A frame on its own has no strip.
    expect(burstStrip(frames, lone, loose)).toEqual([]);
  });

  it("lays one burst open in place, whatever the stacking and the filters hide", () => {
    const frames = [...burst([90, 80, 70], 40), ...burst([85, 60, 50], 41), ...burst([75], 42)];
    const picks = suggestions(frames);
    const ids = (from: number, to: number) => frames.slice(from, to).map((frame) => frame.id);
    // Stacked: the opened burst has a cell for each frame, the others stay one cell each.
    const stacked = visibleItems(frames, openingFilters, picks, null, 41);
    expect(stacked.map((item) => item.photo.id)).toEqual([frames[0].id, ...ids(3, 6), frames[6].id]);
    expect(stacked.map((item) => item.open)).toEqual([false, true, true, true, false]);
    expect(stacked.map((item) => item.stack)).toEqual([3, 0, 0, 0, 1]);
    // Only the best frames shown: the opened burst is whole all the same, in its place.
    const best = visibleItems(frames, { ...defaultFilters, pick: "best" }, picks, null, 41);
    expect(best.map((item) => item.photo.id)).toEqual([frames[0].id, ...ids(3, 6), frames[6].id]);
    // What "select all" takes is still only what the filter lets through.
    expect(framesShown(frames, { ...defaultFilters, pick: "best" }, picks)).toEqual([frames[0].id, frames[3].id, frames[6].id]);
    // No burst opened: nothing is marked open.
    expect(visibleItems(frames, openingFilters, picks).some((item) => item.open)).toBe(false);
  });

  it("compares a frame with its whole burst when the filter leaves it alone", () => {
    const frames = [...burst([90, 80, 70], 0), ...burst([85, 60], 1)];
    const picks = suggestions(frames);
    const first = frames.slice(0, 3).map((frame) => frame.id);
    // Only the best frames are shown: the burst behind one of them is still one key away.
    expect(burstMates(frames, frames[0], { ...defaultFilters, pick: "best" }, picks)).toEqual(first);
    // Two or more of the burst pass the filter: those are what is compared.
    expect(burstMates(frames, frames[1], { ...defaultFilters, pick: "drop" }, picks)).toEqual(first.slice(1));
    expect(burstMates(frames, frames[0], defaultFilters, picks)).toEqual(first);
  });

  it("filters the shoot down to one tag, and rejecting keeps a frame there", () => {
    const frames = [...burst([90, 80, 70], 0), ...burst([50], 1)];
    frames[2] = { ...frames[2], flag: -1 };
    const shown = visibleItems(frames, { ...defaultFilters, pick: "drop" }).map((item) => item.photo.id);
    expect(shown).toEqual([frames[1].id, frames[2].id]);
    const best = visibleItems(frames, { ...defaultFilters, pick: "best" }).map((item) => item.photo.id);
    expect(best).toEqual([frames[0].id, frames[3].id]);
  });

  it("ranks by the sharpness where the camera focused, not the tied detector scores", () => {
    const frames = focused([
      [100, 300],
      [100, 1600],
      [100, 900]
    ]);
    const picks = suggestions(frames);
    expect(frames.map((frame) => picks.get(frame.id)?.pick)).toEqual(["drop", "best", "drop"]);
    expect(picks.get(frames[1].id)?.measures).toEqual(["focus", "subject", "sharpness"]);
  });

  it("keeps a weak subject below a usable one however sharp its focus", () => {
    const frames = focused([
      [40, 5000],
      [90, 200]
    ]);
    expect(suggestions(frames).get(frames[1].id)?.pick).toBe("best");
  });

  it("drops a measured frame the camera found no focus for", () => {
    const frames = focused([
      [100, null],
      [100, 400]
    ]);
    const picks = suggestions(frames);
    expect(picks.get(frames[0].id)).toMatchObject({ pick: "drop", rank: 1 });
    expect(picks.get(frames[1].id)?.pick).toBe("best");
  });
});
