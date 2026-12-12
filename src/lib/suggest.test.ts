import { describe, expect, it } from "vitest";
import type { Photo, Score } from "../api";
import { defaultFilters, framesShown, openingFilters, visibleItems } from "./filters";
import { pickCounts, pickOf, suggestions } from "./suggest";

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
