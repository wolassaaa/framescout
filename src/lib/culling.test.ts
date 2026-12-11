import { describe, expect, it } from "vitest";
import type { Photo } from "../api";
import { assignBursts, captureSeconds } from "./bursts";
import { collectionOf, defaultFilters, flagCounts, isFiltering, matches, shutterBucket, visibleItems } from "./filters";
import { emptyHistory, HISTORY_LIMIT, marksOf, planChanges, record, redo, undo, withMarks, type MarkEdit } from "./marks";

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
  ...patch
});

/** Applies an edit the way the app does: plan, record, apply. */
function act(state: { photos: Photo[]; history: ReturnType<typeof emptyHistory> }, ids: string[], edit: MarkEdit) {
  const targets = state.photos.filter((item) => ids.includes(item.id));
  const changes = planChanges(targets, edit);
  state.history = record(state.history, changes);
  state.photos = withMarks(state.photos, new Map(changes.map((change) => [change.id, change.after])));
}

function step(state: { photos: Photo[]; history: ReturnType<typeof emptyHistory> }, direction: "undo" | "redo") {
  const result = direction === "undo" ? undo(state.history) : redo(state.history);
  if (!result) return false;
  state.history = result.history;
  state.photos = withMarks(state.photos, new Map(result.restore));
  return true;
}

describe("marks and undo", () => {
  it("survives 100 decisions and 10 undos with the right final state", () => {
    const photos = Array.from({ length: 120 }, (_, index) => photo(`p${index}`));
    const state = { photos, history: emptyHistory() };
    const edits: MarkEdit[] = [
      { kind: "flag", flag: 1 },
      { kind: "flag", flag: -1 },
      { kind: "rating", rating: 3 },
      { kind: "color", color: "red" }
    ];
    for (let index = 0; index < 100; index += 1) act(state, [`p${index}`], edits[index % edits.length]);
    for (let index = 0; index < 10; index += 1) expect(step(state, "undo")).toBe(true);

    const byId = new Map(state.photos.map((item) => [item.id, item]));
    for (let index = 0; index < 90; index += 1) {
      const marks = marksOf(byId.get(`p${index}`)!);
      const edit = edits[index % edits.length];
      if (edit.kind === "flag") expect(marks.flag).toBe(edit.flag);
      if (edit.kind === "rating") expect(marks.rating).toBe(3);
      if (edit.kind === "color") expect(marks.color).toBe("red");
    }
    for (let index = 90; index < 120; index += 1) expect(marksOf(byId.get(`p${index}`)!)).toEqual({ flag: 0, rating: 0, color: null });

    // Redo puts the last undone change back; a new edit clears the redo stack.
    expect(step(state, "redo")).toBe(true);
    expect(marksOf(state.photos.find((item) => item.id === "p90")!).rating).toBe(3);
    act(state, ["p100"], { kind: "flag", flag: 1 });
    expect(step(state, "redo")).toBe(false);
  });

  it("undoes a batch as one step", () => {
    const state = { photos: [photo("a"), photo("b", { flag: 1 }), photo("c")], history: emptyHistory() };
    act(state, ["a", "b", "c"], { kind: "flag", flag: -1 });
    expect(state.photos.map((item) => item.flag)).toEqual([-1, -1, -1]);
    step(state, "undo");
    expect(state.photos.map((item) => item.flag)).toEqual([0, 1, 0]);
  });

  it("leaves out photos an edit does not change and toggles a repeated colour", () => {
    expect(planChanges([photo("a", { flag: 1 })], { kind: "flag", flag: 1 })).toEqual([]);
    const [change] = planChanges([photo("a", { color: "red" })], { kind: "color", color: "red" });
    expect(change.after.color).toBeNull();
    const batch = planChanges([photo("a", { color: "red" }), photo("b")], { kind: "color", color: "red" });
    expect(batch.map((item) => item.after.color)).toEqual(["red"]);
  });

  it("keeps a bounded history", () => {
    let history = emptyHistory();
    for (let index = 0; index < HISTORY_LIMIT + 20; index += 1)
      history = record(history, [{ id: "a", before: { flag: 0, rating: 0, color: null }, after: { flag: 1, rating: 0, color: null } }]);
    expect(history.past.length).toBe(HISTORY_LIMIT);
  });
});

describe("filters", () => {
  it("buckets shutter speeds for frozen action and panning", () => {
    expect(shutterBucket(1 / 2000)).toBe("fast");
    expect(shutterBucket(1 / 1000)).toBe("fast");
    expect(shutterBucket(1 / 500)).toBe("mid");
    expect(shutterBucket(1 / 250)).toBe("mid");
    expect(shutterBucket(1 / 60)).toBe("slow");
    expect(shutterBucket(null)).toBeNull();
  });

  it("combines decision, stars, colour and camera", () => {
    const kept = photo("a", { flag: 1, rating: 4, color: "green" });
    expect(matches(kept, { ...defaultFilters, flag: "kept", minRating: 3, color: "green" })).toBe(true);
    expect(matches(kept, { ...defaultFilters, flag: "unflagged" })).toBe(false);
    expect(matches(kept, { ...defaultFilters, camera: "R6" })).toBe(false);
    expect(flagCounts([kept, photo("b"), photo("c", { flag: -1 })])).toEqual({ all: 3, unflagged: 1, kept: 1, rejected: 1 });
  });

  it("shows one collection's photos, and every photo when the collection is gone", () => {
    const photos = ["a", "b", "c", "d"].map((id) => photo(id));
    const collections = [
      { cover: "a", photos: ["a", "c"] },
      { cover: "b", photos: ["b"] }
    ];
    // Any photo of a collection names it.
    const filters = { ...defaultFilters, collection: "c" };
    const within = collectionOf(collections, filters.collection);
    expect(visibleItems(photos, filters, new Map(), within).map((item) => item.photo.id)).toEqual(["a", "c"]);
    expect(isFiltering(filters)).toBe(true);
    // A photo in no collection (the groups were worked out again): nothing is hidden.
    expect(collectionOf(collections, "d")).toBe(null);
    expect(collectionOf(collections, null)).toBe(null);
    expect(visibleItems(photos, { ...defaultFilters, collection: "d" }, new Map(), null)).toHaveLength(4);
  });

  it("stacks bursts behind their best frame", () => {
    const photos = [
      photo("a", { burst: 0, flag: -1 }),
      photo("b", { burst: 0, rating: 2 }),
      photo("c", { burst: 0 }),
      photo("d", { burst: 1 })
    ];
    const items = visibleItems(photos, { ...defaultFilters, stack: true });
    expect(items.map((item) => [item.photo.id, item.frame, item.stack])).toEqual([
      ["b", 1, 3],
      ["d", 3, 1]
    ]);
  });
});

describe("bursts", () => {
  it("groups frames less than a second apart from one camera", () => {
    expect(captureSeconds("1970-01-01T00:00:01.25")).toBe(1.25);
    const photos = assignBursts([
      photo("a", { capturedAt: "2026-03-13T14:00:00.10" }),
      photo("b", { capturedAt: "2026-03-13T14:00:00.50" }),
      photo("c", { capturedAt: "2026-03-13T14:00:03.00" }),
      photo("d", { capturedAt: "2026-03-13T14:00:03.10", camera: "R6" }),
      photo("e")
    ]);
    expect(photos.map((item) => [item.burst, item.burstSize])).toEqual([
      [0, 2],
      [0, 2],
      [1, 1],
      [2, 1],
      [3, 1]
    ]);
  });
});
