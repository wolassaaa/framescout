import { describe, expect, it } from "vitest";
import type { Photo, Subject } from "../api";
import { framesShown, openingFilters, visibleItems, type Filters } from "./filters";
import { planMark, withMarks, type MarkEdit } from "./marks";
import { coverOnly, markTargets } from "./selection";
import { suggestions } from "./suggest";

const car = (score: number): Subject => ({ category: "car", score, box: null, parts: [] });

const photo = (id: string, patch: Partial<Photo> = {}): Photo => ({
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

describe("what a mark goes on", () => {
  const cases: Array<{ name: string; selection: string[]; visible: string[]; cursor: string | null; ids: string[]; fromSelection: boolean }> = [
    { name: "nothing selected: the photo under the cursor", selection: [], visible: ["a", "b"], cursor: "a", ids: ["a"], fromSelection: false },
    { name: "a selection on show: all of it", selection: ["a", "b"], visible: ["a", "b", "c"], cursor: "c", ids: ["a", "b"], fromSelection: true },
    { name: "a selection partly filtered out: only what is on show", selection: ["a", "b"], visible: ["b", "c"], cursor: "c", ids: ["b"], fromSelection: true },
    { name: "a selection all filtered out: the photo under the cursor", selection: ["a", "b"], visible: ["c"], cursor: "c", ids: ["c"], fromSelection: false },
    { name: "nothing on show and no cursor: nothing", selection: ["a"], visible: [], cursor: null, ids: [], fromSelection: false }
  ];
  for (const { name, selection, visible, cursor, ids, fromSelection } of cases) {
    it(name, () => {
      expect(markTargets(new Set(selection), new Set(visible), cursor)).toEqual({ ids, fromSelection });
    });
  }

  it("Ctrl+A and P on the best frames, then X on one frame to drop, marks only that frame", () => {
    // Three bursts of three cars: each keeps its first frame (best) and drops the other two.
    let photos = [0, 1, 2].flatMap((burst) =>
      [99, 70, 60].map((score, frame) => photo(`b${burst}f${frame}`, { burst, burstSize: 3, subject: car(score - burst) }))
    );
    const press = (selection: Set<string>, filters: Filters, cursor: string, edit: MarkEdit) => {
      const visible = new Set(framesShown(photos, filters, suggestions(photos)));
      const { ids } = markTargets(selection, visible, cursor);
      const { changes } = planMark(
        photos.filter((item) => ids.includes(item.id)),
        edit
      );
      photos = withMarks(photos, new Map(changes.map((change) => [change.id, change.after])));
      return ids;
    };

    const best: Filters = { ...openingFilters, pick: "best" };
    const selection = new Set(framesShown(photos, best, suggestions(photos)));
    expect([...selection]).toEqual(["b0f0", "b1f0", "b2f0"]);
    expect(press(selection, best, "b0f0", { kind: "flag", flag: 1 })).toEqual(["b0f0", "b1f0", "b2f0"]);

    // The switch to the frames to drop clears the selection; even if it did not,
    // the frames it holds are not on show there, so X goes on the cursor's frame.
    const drop: Filters = { ...openingFilters, pick: "drop" };
    expect(press(selection, drop, "b1f2", { kind: "flag", flag: -1 })).toEqual(["b1f2"]);
    expect(press(new Set(), drop, "b2f1", { kind: "flag", flag: -1 })).toEqual(["b2f1"]);

    const flags = Object.fromEntries(photos.map((item) => [item.id, item.flag]));
    expect(flags).toEqual({
      b0f0: 1, b0f1: 0, b0f2: 0,
      b1f0: 1, b1f1: 0, b1f2: -1,
      b2f0: 1, b2f1: -1, b2f2: 0
    });
  });
});

describe("a mark on a stack's cover", () => {
  it("is told, with how many frames the stack holds, when it went on the cover alone", () => {
    // X under the cursor on a stack of six: only the cover is marked.
    expect(coverOnly({ stack: 6 }, 1, false)).toBe(6);
    // A frame of its own, a burst laid open, or a batch: what is marked shows.
    expect(coverOnly({ stack: 1 }, 1, false)).toBeNull();
    expect(coverOnly({ stack: 0 }, 1, false)).toBeNull();
    expect(coverOnly({ stack: 6 }, 4, true)).toBeNull();
    expect(coverOnly({ stack: 6 }, 1, true)).toBeNull();
    expect(coverOnly(undefined, 1, false)).toBeNull();
  });

  it("the stacked grid's cover is what X goes on, and the stack shows no strike after it", () => {
    let photos = [0, 1, 2].map((frame) => photo(`f${frame}`, { burstSize: 3, subject: car(99 - frame * 10) }));
    const shown = visibleItems(photos, openingFilters);
    expect(shown).toHaveLength(1);
    const cover = shown[0];
    const { ids, fromSelection } = markTargets(new Set(), new Set(framesShown(photos, openingFilters)), cover.photo.id);
    const { changes } = planMark(
      photos.filter((item) => ids.includes(item.id)),
      { kind: "flag", flag: -1 }
    );
    expect(changes.map((change) => change.id)).toEqual([cover.photo.id]);
    expect(coverOnly(cover, ids.length, fromSelection)).toBe(3);
    // Rejected, the cover hands the stack to another frame: nothing on screen says what happened.
    photos = withMarks(photos, new Map(changes.map((change) => [change.id, change.after])));
    expect(visibleItems(photos, openingFilters)[0].photo.id).not.toBe(cover.photo.id);
  });
});

describe("a batch reject passes over photos picked out by hand", () => {
  it("X on ten selected photos, two of them starred or labelled, rejects eight and says two were skipped", () => {
    const targets = Array.from({ length: 10 }, (_, index) => photo(`p${index}`));
    targets[3] = { ...targets[3], rating: 4 };
    targets[7] = { ...targets[7], color: "green" };
    const { changes, spared } = planMark(targets, { kind: "flag", flag: -1 });
    expect(changes).toHaveLength(8);
    expect(changes.every((change) => change.after.flag === -1)).toBe(true);
    expect(changes.map((change) => change.id)).not.toContain("p3");
    expect(changes.map((change) => change.id)).not.toContain("p7");
    expect(spared).toBe(2);
  });

  it("a starred photo marked on its own, a keep, or one already rejected is not a skip", () => {
    const starred = photo("a", { rating: 5 });
    expect(planMark([starred], { kind: "flag", flag: -1 })).toEqual({
      changes: [{ id: "a", before: { flag: 0, rating: 5, color: null }, after: { flag: -1, rating: 5, color: null } }],
      spared: 0
    });
    expect(planMark([starred, photo("b")], { kind: "flag", flag: 1 }).spared).toBe(0);
    expect(planMark([{ ...starred, flag: -1 }, photo("b")], { kind: "flag", flag: -1 })).toMatchObject({ spared: 0 });
    expect(planMark([starred, photo("b")], { kind: "rating", rating: 0 }).changes).toHaveLength(1);
  });
});
