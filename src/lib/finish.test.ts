import { describe, expect, it } from "vitest";
import type { FinishPlan, FinishReport, Photo } from "../api";
import {
  canRecycle,
  canWriteSidecars,
  demoPlan,
  finishActions,
  finishHadProblems,
  firstProblems,
  storedDestination,
  storedLabelNames,
  storeDestination,
  storeLabelNames
} from "./finish";

const photo = (id: string, patch: Partial<Photo> = {}): Photo => ({
  id,
  shootId: "s",
  fileName: `${id}.JPG`,
  jpegPath: `/p/${id}.JPG`,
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
  ...patch
});

const plan = (patch: Partial<FinishPlan> = {}): FinishPlan => ({
  kept: 2,
  rejected: 2,
  unflagged: 2,
  recycleFiles: 4,
  recycleBytes: 4000,
  recycleRefused: null,
  missing: 0,
  sidecars: 2,
  sidecarsExisting: 1,
  jpegOnly: 1,
  writeRefused: null,
  token: "t",
  ...patch
});

const report = (patch: Partial<FinishReport> = {}): FinishReport => ({
  batchId: "b",
  recycledPhotos: 2,
  recycledFiles: 4,
  recycledBytes: 4000,
  recycleRefused: null,
  recycleFailed: [],
  recycleSkipped: 0,
  lost: [],
  sidecarsCreated: 1,
  sidecarsMerged: 1,
  sidecarsUnchanged: 0,
  sidecarFailed: [],
  jpegOnly: 1,
  writeRefused: null,
  ...patch
});

describe("finishing a shoot", () => {
  it("counts the demo plan the way the desktop core does", () => {
    // The same six photos as the Rust tests: a and f rejected, b and c kept, d rated, e untouched.
    const photos = [
      photo("a", { flag: -1, rawPath: "/p/a.CR3" }),
      photo("b", { flag: 1, rating: 5, color: "red", rawPath: "/p/b.CR3" }),
      photo("c", { flag: 1, rating: 3 }),
      photo("d", { rating: 4, rawPath: "/p/d.CR3" }),
      photo("e", { rawPath: "/p/e.CR3" }),
      photo("f", { flag: -1 })
    ];
    expect(demoPlan(photos)).toMatchObject({
      kept: 2,
      rejected: 2,
      unflagged: 2,
      recycleFiles: 3,
      recycleBytes: 2000,
      sidecars: 2,
      jpegOnly: 1
    });
  });

  it("never offers to recycle on a volume without a Recycle Bin", () => {
    for (const refusal of ["removable-media", "network", "no-recycle-bin", "bin-disabled", "too-large"] as const) {
      const refused = plan({ recycleRefused: refusal });
      expect(canRecycle(refused)).toBe(false);
      expect(finishActions(refused, true, true)).toEqual({ recycle: false, writeSidecars: true, any: true });
    }
    // A card refuses both: confirming would do nothing, so it is not offered.
    const card = plan({ recycleRefused: "removable-media", writeRefused: "removable-media" });
    expect(finishActions(card, true, true).any).toBe(false);
  });

  it("does only what was ticked and what there is to do", () => {
    expect(finishActions(plan(), true, true)).toEqual({ recycle: true, writeSidecars: true, any: true });
    expect(finishActions(plan(), false, true)).toEqual({ recycle: false, writeSidecars: true, any: true });
    expect(finishActions(plan(), false, false).any).toBe(false);
    const nothing = plan({ rejected: 0, recycleFiles: 0, recycleBytes: 0, sidecars: 0 });
    expect(canRecycle(nothing)).toBe(false);
    expect(canWriteSidecars(nothing)).toBe(false);
    expect(finishActions(nothing, true, true).any).toBe(false);
  });

  it("flags a run that left something to read", () => {
    expect(finishHadProblems(report())).toBe(false);
    expect(finishHadProblems(report({ lost: ["D:/p/a.JPG"] }))).toBe(true);
    expect(finishHadProblems(report({ recycleFailed: [{ fileName: "a.CR3", reason: "in use" }] }))).toBe(true);
    expect(finishHadProblems(report({ recycleRefused: "network" }))).toBe(true);
    expect(finishHadProblems(report({ recycleSkipped: 3 }))).toBe(true);
  });

  it("shows the first problems and counts the rest", () => {
    const problems = Array.from({ length: 8 }, (_, index) => ({ fileName: `${index}.xmp`, reason: "changed" }));
    const { shown, more } = firstProblems(problems, 5);
    expect(shown).toHaveLength(5);
    expect(more).toBe(3);
    expect(firstProblems(problems.slice(0, 2))).toEqual({ shown: problems.slice(0, 2), more: 0 });
  });

  it("remembers the colour label language", () => {
    const stored = new Map<string, string>();
    const storage = {
      getItem: (key: string) => stored.get(key) ?? null,
      setItem: (key: string, value: string) => void stored.set(key, value)
    };
    expect(storedLabelNames(storage)).toBe("chinese");
    storeLabelNames("english", storage);
    expect(storedLabelNames(storage)).toBe("english");
    expect(storedLabelNames(undefined)).toBe("chinese");
  });

  it("sends rejects to the holding folder until the user picks the Recycle Bin", () => {
    const stored = new Map<string, string>();
    const storage = {
      getItem: (key: string) => stored.get(key) ?? null,
      setItem: (key: string, value: string) => void stored.set(key, value)
    };
    expect(storedDestination(storage)).toBe("holding");
    storeDestination("recycle-bin", storage);
    expect(storedDestination(storage)).toBe("recycle-bin");
    stored.set("framescout-finish-destination", "somewhere-else");
    expect(storedDestination(storage)).toBe("holding");
    expect(storedDestination(undefined)).toBe("holding");
  });
});
