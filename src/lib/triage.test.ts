import { describe, expect, it } from "vitest";
import type { Photo, Subject } from "../api";
import {
  agreement,
  calibration,
  CALIBRATION_BURSTS,
  clearBursts,
  GOOD_SCORE,
  storeCalibration,
  storedCalibration,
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

  it("is uncertain once a frame has been marked by hand: the review is where that is settled", () => {
    const frames = burst([99, 95]);
    frames[1].flag = 1;
    expect(triage(frames)).toEqual({ clear: false, why: "touched" });
  });
});

describe("how often the proposal is confirmed as it stands", () => {
  it("counts the bursts whose every frame is decided, and those decided exactly as proposed", () => {
    const asProposed = burst([90, 99], 0); // keeps the 99
    asProposed[0].flag = -1;
    asProposed[1].flag = 1;
    const changed = burst([90, 99], 1);
    changed[0].flag = 1;
    changed[1].flag = 1;
    const open = burst([90, 99], 2);
    open[0].flag = 1;
    expect(agreement([...asProposed, ...changed, ...open])).toEqual({ decided: 2, unchanged: 1 });
  });

  it("counts only bursts that would be clear: those are the ones confirmed together", () => {
    const weak = burst([40, 50]);
    weak[0].flag = -1;
    weak[1].flag = 1;
    expect(agreement(weak)).toEqual({ decided: 0, unchanged: 0 });
  });
});

describe("when the clear bursts may be confirmed together", () => {
  it("waits for a hundred bursts reviewed one by one, or half the shoot when it has fewer than two hundred", () => {
    expect(CALIBRATION_BURSTS).toBe(100);
    expect(calibration({ decided: 99, unchanged: 99 }, 1000)).toEqual({ open: false, need: 100, rate: 1 });
    expect(calibration({ decided: 100, unchanged: 80 }, 1000)).toEqual({ open: true, need: 100, rate: 0.8 });
    expect(calibration({ decided: 30, unchanged: 30 }, 60)).toEqual({ open: true, need: 30, rate: 1 });
  });

  it("stays shut while fewer than four in five were confirmed unchanged", () => {
    expect(calibration({ decided: 100, unchanged: 79 }, 1000).open).toBe(false);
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

  it("confirms with Enter once, holds a burst back with X or Space, and undoes with Ctrl+Z", () => {
    expect(sweepAction(press("Enter"), true)).toBe("confirm");
    expect(sweepAction(press("Enter", { repeat: true }), true)).toBeNull();
    expect(sweepAction(press("x"), true)).toBe("hold");
    expect(sweepAction(press(" "), true)).toBe("hold");
    expect(sweepAction(press("z", { ctrlKey: true }), true)).toBe("undo");
    expect(sweepAction(press("z"), true)).toBe("enlarge");
  });

  it("hears nothing while a dialog is in front", () => {
    expect(sweepAction(press("Enter"), false)).toBeNull();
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

describe("remembering a calibration that passed", () => {
  const memory = () => {
    const items = new Map<string, string>();
    return { getItem: (key: string) => items.get(key) ?? null, setItem: (key: string, value: string) => void items.set(key, value) };
  };

  it("keeps one that passed, so the other shoots open too", () => {
    const storage = memory();
    expect(storedCalibration(storage)).toBeNull();
    storeCalibration({ decided: 100, unchanged: 85 }, storage);
    expect(storedCalibration(storage)).toEqual({ decided: 100, unchanged: 85 });
  });

  it("does not keep one that has not passed: too few bursts, or too many changed", () => {
    const storage = memory();
    storeCalibration({ decided: 40, unchanged: 40 }, storage);
    storeCalibration({ decided: 100, unchanged: 70 }, storage);
    expect(storedCalibration(storage)).toBeNull();
  });

  it("ignores what it cannot read", () => {
    const storage = memory();
    storage.setItem("framescout-sweep-calibrated", "{broken");
    expect(storedCalibration(storage)).toBeNull();
    storage.setItem("framescout-sweep-calibrated", JSON.stringify({ decided: 5, unchanged: 9 }));
    expect(storedCalibration(storage)).toBeNull();
  });
});
