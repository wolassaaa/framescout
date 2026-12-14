import { describe, expect, it } from "vitest";
import type { Photo, Subject } from "../api";
import { opened } from "./burstReview";
import { t } from "../strings";
import {
  calibration,
  CALIBRATION_BURSTS,
  carGroups,
  clearBursts,
  GOOD_SCORE,
  recordReview,
  reviewed,
  sweep,
  sweepAction,
  triage
} from "./triage";

const subject = (score: number, category: Subject["category"] = "car"): Subject => ({ category, score, box: null, parts: [] });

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

/** One burst whose frames have these scores, in capture order. */
const burst = (scores: Array<number | [number, Subject["category"]]>, burstIndex = 0) =>
  scores.map((entry) => {
    const [score, category] = Array.isArray(entry) ? entry : [entry, "car" as const];
    return photo({ burst: burstIndex, burstSize: scores.length, subject: subject(score, category) });
  });

describe("telling clear bursts from uncertain ones", () => {
  it("is clear when the frames it keeps are good pictures of a car or people", () => {
    expect(triage(burst([90, 95, 99]))).toEqual({ clear: true });
    expect(triage(burst([[GOOD_SCORE, "people"]]))).toEqual({ clear: true });
  });

  it("is uncertain while the detector has not looked at every frame", () => {
    const frames = burst([95, 95]);
    frames[1].subject = null;
    expect(triage(frames)).toEqual({ clear: false, why: "unscored" });
  });

  it("is uncertain when the best frame shows only a scene or a crowd", () => {
    expect(triage(burst([[99, "scene"], 50]))).toEqual({ clear: false, why: "noSubject" });
    expect(triage(burst([[99, "crowd"]]))).toEqual({ clear: false, why: "noSubject" });
  });

  it("is uncertain when a frame it would keep is weak", () => {
    expect(triage(burst([GOOD_SCORE - 1]))).toEqual({ clear: false, why: "weak" });
    // 21 frames keep three: the third best is 70.
    expect(triage(burst([99, 98, 70, ...Array(18).fill(10)]))).toEqual({ clear: false, why: "weak" });
  });

  it("is uncertain when the frames it keeps show different subjects", () => {
    expect(triage(burst([99, [98, "people"], ...Array(6).fill(10)]))).toEqual({ clear: false, why: "mixed" });
  });

  it("is uncertain when a frame it would reject is a good picture of another subject", () => {
    expect(triage(burst([99, [GOOD_SCORE, "people"]]))).toEqual({ clear: false, why: "otherSubject" });
    // A weak frame of another subject, or a scene, does not count.
    expect(triage(burst([99, [GOOD_SCORE - 1, "people"], [99, "scene"]]))).toEqual({ clear: true });
  });

  it("is uncertain when its cars fall into two collections, and the sheet leaves it out", () => {
    // Thirty frames, two different cars passing in turn: one collection each.
    const frames = burst(Array.from({ length: 30 }, () => 95));
    const red = frames.filter((_, index) => index % 2 === 0).map((frame) => frame.id);
    const blue = frames.filter((_, index) => index % 2 === 1).map((frame) => frame.id);
    const groups = carGroups([
      { cover: red[0], photos: red },
      { cover: blue[0], photos: blue }
    ]);
    expect(triage(frames, true, groups)).toEqual({ clear: false, why: "severalCars" });
    // The review's title says why, in the words the person reads.
    expect(triage(frames, false, groups)).toEqual({ clear: false, why: "severalCars" });
    expect(t.review.doubt.severalCars).toContain("这组里不止一辆车");
    expect(sweep(frames, new Set(), undefined, groups).entries).toEqual([]);
    expect(clearBursts(frames, groups)).toBe(0);
    // Before the collections are worked out it is judged as before.
    expect(triage(frames)).toEqual({ clear: true });
    expect(sweep(frames, new Set()).bursts).toBe(1);
  });

  it("takes one frame in another collection for the grouping's noise, not a second car", () => {
    const frames = burst(Array.from({ length: 10 }, () => 95));
    const groups = carGroups([
      { cover: frames[0].id, photos: frames.slice(0, 9).map((frame) => frame.id) },
      { cover: frames[9].id, photos: [frames[9].id, "elsewhere"] }
    ]);
    expect(triage(frames, true, groups)).toEqual({ clear: true });
    const two = carGroups([
      { cover: frames[0].id, photos: frames.slice(0, 8).map((frame) => frame.id) },
      { cover: frames[8].id, photos: frames.slice(8).map((frame) => frame.id) }
    ]);
    expect(triage(frames, true, two)).toEqual({ clear: false, why: "severalCars" });
  });

  it("is uncertain once a frame has been marked by hand: the review is where that is settled", () => {
    const frames = burst([99, 95]);
    frames[1].flag = 1;
    expect(triage(frames)).toEqual({ clear: false, why: "touched" });
  });
});

const memory = () => {
  const items = new Map<string, string>();
  return { getItem: (key: string) => items.get(key) ?? null, setItem: (key: string, value: string) => void items.set(key, value) };
};

/** Confirms a burst in the review as it opened, keeping `keep` (the proposal by default). */
const confirmAsOpened = (frames: Photo[], storage: ReturnType<typeof memory>, keep?: number) => {
  const asOpened = opened(frames);
  const byId = new Map(frames.map((frame) => [frame.id, frame]));
  recordReview(frames, asOpened, asOpened.order.map((id) => byId.get(id)!), keep ?? asOpened.keep, new Map(), storage);
};

describe("how often the proposal is confirmed as it stands", () => {
  it("counts clear bursts confirmed one by one, and those confirmed exactly as proposed", () => {
    const storage = memory();
    expect(reviewed(storage)).toEqual({ decided: 0, unchanged: 0 });
    confirmAsOpened(burst([90, 99], 0), storage);
    confirmAsOpened(burst([90, 99], 1), storage, 2);
    const flipped = burst([90, 99], 2);
    const asOpened = opened(flipped);
    const byId = new Map(flipped.map((frame) => [frame.id, frame]));
    recordReview(
      flipped,
      asOpened,
      asOpened.order.map((id) => byId.get(id)!),
      1,
      new Map([
        [flipped[0].id, "keep" as const],
        [flipped[1].id, "reject" as const]
      ]),
      storage
    );
    expect(reviewed(storage)).toEqual({ decided: 3, unchanged: 1 });
  });

  it("counts only bursts that would be clear, seen for the first time", () => {
    const storage = memory();
    confirmAsOpened(burst([40, 50]), storage);
    const seen = burst([90, 99]);
    seen[0].flag = -1;
    seen[1].flag = 1;
    confirmAsOpened(seen, storage);
    expect(reviewed(storage)).toEqual({ decided: 0, unchanged: 0 });
  });

  it("judges against what the review showed when it opened the burst, and leaves out one it opened unscored", () => {
    const storage = memory();
    const frames = burst([90, 99]);
    // Opened ranked by sharpness, the 90 first; the scores came in after.
    const shown = { order: [frames[0].id, frames[1].id], scored: true };
    recordReview(frames, shown, [frames[0], frames[1]], 1, new Map(), storage);
    expect(reviewed(storage)).toEqual({ decided: 1, unchanged: 1 });
    const unscored = burst([90, 99], 1);
    recordReview(unscored, { order: [unscored[0].id, unscored[1].id], scored: false }, unscored, 1, new Map(), storage);
    expect(reviewed(storage)).toEqual({ decided: 1, unchanged: 1 });
  });

  it("lets a second look correct what was counted, but does not count a burst first confirmed on the sheet", () => {
    const storage = memory();
    const frames = burst([90, 99]);
    confirmAsOpened(frames, storage);
    frames[0].flag = -1;
    frames[1].flag = 1;
    confirmAsOpened(frames, storage, 2);
    expect(reviewed(storage)).toEqual({ decided: 1, unchanged: 0 });
    const swept = burst([90, 99], 1);
    swept[0].flag = -1;
    swept[1].flag = 1;
    confirmAsOpened(swept, storage, 2);
    expect(reviewed(storage)).toEqual({ decided: 1, unchanged: 0 });
  });

  it("counts a burst once: confirming it again after an undo replaces what was counted", () => {
    const storage = memory();
    const frames = burst([90, 99]);
    confirmAsOpened(frames, storage, 2);
    confirmAsOpened(frames, storage);
    expect(reviewed(storage)).toEqual({ decided: 1, unchanged: 1 });
  });

  it("follows the most recent three hundred", () => {
    const storage = memory();
    for (let index = 0; index < 320; index += 1) confirmAsOpened(burst([90, 99], index), storage, index < 20 ? 2 : undefined);
    expect(reviewed(storage)).toEqual({ decided: 300, unchanged: 300 });
  });

  it("ignores what it cannot read", () => {
    const storage = memory();
    storage.setItem("framescout-sweep-reviewed", "{broken");
    expect(reviewed(storage)).toEqual({ decided: 0, unchanged: 0 });
    storage.setItem("framescout-sweep-reviewed", JSON.stringify([["a", 1], ["b", 7], 3]));
    expect(reviewed(storage)).toEqual({ decided: 1, unchanged: 1 });
  });
});

describe("when the clear bursts may be confirmed together", () => {
  it("waits for a hundred clear bursts reviewed one by one, across shoots", () => {
    expect(CALIBRATION_BURSTS).toBe(100);
    expect(calibration({ decided: 99, unchanged: 99 })).toEqual({ open: false, need: 100, rate: 1 });
    expect(calibration({ decided: 100, unchanged: 80 })).toEqual({ open: true, need: 100, rate: 0.8 });
  });

  it("stays shut while fewer than four in five were confirmed unchanged", () => {
    expect(calibration({ decided: 100, unchanged: 79 }).open).toBe(false);
  });
});

describe("confirming the clear bursts together", () => {
  it("keeps the frames each clear burst preselects and rejects the rest, as one change", () => {
    const clear = burst([90, 99], 0);
    const uncertain = burst([50, 60], 1);
    const swept = sweep([...clear, ...uncertain], new Set());
    expect(swept.bursts).toBe(1);
    expect(swept.kept).toBe(1);
    expect(swept.entries[0].kept.map((item) => item.id)).toEqual([clear[1].id]);
    expect(swept.changes).toEqual([
      { id: clear[1].id, before: { flag: 0, rating: 0, color: null }, after: { flag: 1, rating: 0, color: null } },
      { id: clear[0].id, before: { flag: 0, rating: 0, color: null }, after: { flag: -1, rating: 0, color: null } }
    ]);
    expect(swept.rejected).toBe(1);
    expect(swept.rejectedBytes).toBe(1000);
    expect(swept.entries.map((entry) => entry.key)).toEqual([clear[0].id]);
  });

  it("leaves out a burst sent back to the review", () => {
    const first = burst([99, 90], 0);
    const second = burst([99, 90], 1);
    const swept = sweep([...first, ...second], new Set([second[0].id]));
    expect(swept.bursts).toBe(1);
    expect(swept.changes.map((change) => change.id)).toEqual([first[0].id, first[1].id]);
    expect(swept.held).toBe(1);
    // The burst held back still shows, so it can be let go again.
    expect(swept.entries.map((entry) => entry.held)).toEqual([false, true]);
  });

  it("leaves a frame given stars or a colour as it is, and counts it", () => {
    const starred = burst([90, 99, 95], 0);
    starred[0].rating = 3;
    const labelled = burst([99, 80], 1);
    labelled[1].color = "red";
    const swept = sweep([...starred, ...labelled], new Set());
    expect(swept.bursts).toBe(2);
    expect(swept.spared).toBe(2);
    expect(swept.rejected).toBe(1);
    expect(swept.rejectedBytes).toBe(1000);
    const rejectedIds = swept.changes.filter((change) => change.after.flag === -1).map((change) => change.id);
    expect(rejectedIds).toEqual([starred[2].id]);
    expect(swept.changes.some((change) => change.id === starred[0].id || change.id === labelled[1].id)).toBe(false);
  });

  it("confirms only the bursts that were on the sheet when it opened", () => {
    const first = burst([99, 90], 0);
    const later = burst([99, 90], 1);
    const onSheet = new Set(sweep(first, new Set()).entries.map((entry) => entry.signature));
    const swept = sweep([...first, ...later], new Set(), onSheet);
    expect(swept.bursts).toBe(1);
    expect(swept.changes.map((change) => change.id).sort()).toEqual([first[0].id, first[1].id].sort());
  });
});

describe("keys on the sheet of clear bursts", () => {
  const press = (key: string, patch: Partial<{ ctrlKey: boolean; repeat: boolean; altKey: boolean }> = {}) => ({
    key,
    ctrlKey: false,
    metaKey: false,
    shiftKey: false,
    altKey: false,
    repeat: false,
    ...patch
  });

  it("confirms with Ctrl+Enter once, holds a burst back with X or Space, and undoes with Ctrl+Z", () => {
    expect(sweepAction(press("Enter", { ctrlKey: true }), true)).toBe("confirm");
    expect(sweepAction(press("Enter", { ctrlKey: true, repeat: true }), true)).toBeNull();
    // A plain Enter, the one pressed burst after burst in the review, confirms nothing here.
    expect(sweepAction(press("Enter"), true)).toBeNull();
    expect(sweepAction(press("Enter", { repeat: true }), true)).toBeNull();
    expect(sweepAction({ ...press("Enter", { ctrlKey: true }), shiftKey: true }, true)).toBeNull();
    expect(sweepAction(press("x"), true)).toBe("hold");
    expect(sweepAction(press(" "), true)).toBe("hold");
    expect(sweepAction(press("z", { ctrlKey: true }), true)).toBe("undo");
    expect(sweepAction(press("z"), true)).toBe("enlarge");
  });

  it("hears nothing while a dialog is in front", () => {
    expect(sweepAction(press("Enter", { ctrlKey: true }), false)).toBeNull();
  });
});

describe("counting clear bursts", () => {
  it("judges each burst as if nothing were marked", () => {
    const decidedOne = burst([99, 90], 0);
    decidedOne[0].flag = 1;
    decidedOne[1].flag = -1;
    expect(clearBursts([...decidedOne, ...burst([50], 1), ...burst([95], 2)])).toBe(2);
  });
});
