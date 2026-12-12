import { describe, expect, it } from "vitest";
import type { Photo } from "../api";
import { exportScopes, firstScope } from "./export";

const photo = (id: string, patch: Partial<Photo> = {}) => ({ id, flag: 0, rating: 0, ...patch }) as Photo;

describe("what an export can take", () => {
  const photos = [photo("a", { rating: 3 }), photo("b", { flag: 1 }), photo("c", { flag: -1, rating: 5 }), photo("d"), photo("e", { rating: 1, flag: 1 })];

  it("offers the selected, the starred, the kept and the shown photos, in the shoot's order", () => {
    const scopes = exportScopes(photos, new Set(["d", "a"]), ["e", "b"]);
    expect(scopes.selected).toEqual(["a", "d"]);
    // A rejected photo is not exported for its stars.
    expect(scopes.starred).toEqual(["a", "e"]);
    expect(scopes.kept).toEqual(["b", "e"]);
    expect(scopes.shown).toEqual(["b", "e"]);
  });

  it("starts on the selection, then the starred, the kept, and what is shown", () => {
    const none = new Set<string>();
    expect(firstScope(exportScopes(photos, new Set(["d"]), ["a"]))).toBe("selected");
    expect(firstScope(exportScopes(photos, none, ["a"]))).toBe("starred");
    const unstarred = photos.map((item) => ({ ...item, rating: 0 }));
    expect(firstScope(exportScopes(unstarred, none, ["a"]))).toBe("kept");
    const unmarked = unstarred.map((item) => ({ ...item, flag: 0 }));
    expect(firstScope(exportScopes(unmarked, none, ["a"]))).toBe("shown");
  });
});
