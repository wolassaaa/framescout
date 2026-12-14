import { describe, expect, it } from "vitest";
import { keyOwner, type KeyOwner, type Surfaces } from "./keyboard";

const shoot: Surfaces = { shoot: true, photos: 100, card: false, finishing: false, exporting: false, review: null };

describe("which surface hears the keys", () => {
  const cases: Array<[string, Partial<Surfaces>, KeyOwner]> = [
    ["no shoot open: the library", { shoot: false, photos: 0 }, "library"],
    ["a card offered over the library", { shoot: false, photos: 0, card: true }, "card"],
    ["the grid or the loupe", {}, "shoot"],
    ["the review by burst", { review: {} }, "review"],
    ["the sheet of clear bursts", { review: { sweep: true } }, "sweep"],
    ["the export dialog over the review", { review: {}, exporting: true }, "export"],
    ["the export dialog over the sheet", { review: { sweep: true }, exporting: true }, "export"],
    ["the export dialog over the grid", { exporting: true }, "export"],
    ["finishing over the review", { review: {}, finishing: true }, "finish"],
    ["a card offered over the sheet", { review: { sweep: true }, card: true }, "card"],
    ["a review of a shoot with no photos shows the grid's empty page", { review: {}, photos: 0 }, "shoot"]
  ];
  for (const [name, patch, owner] of cases) {
    it(name, () => {
      expect(keyOwner({ ...shoot, ...patch })).toBe(owner);
    });
  }
});
