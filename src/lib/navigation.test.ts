import { describe, expect, it } from "vitest";
import { gridLayout, moveCursor } from "./navigation";

describe("moveCursor", () => {
  it("moves by rows in the grid and by single photos in the loupe", () => {
    expect(moveCursor(5, "ArrowDown", 100, "grid", 6)).toBe(11);
    expect(moveCursor(5, "ArrowDown", 100, "loupe", 6)).toBe(6);
    expect(moveCursor(5, "ArrowUp", 100, "grid", 6)).toBe(0);
    expect(moveCursor(2, "ArrowUp", 100, "grid", 6)).toBe(0);
  });

  it("clamps at both ends and handles empty shoots", () => {
    expect(moveCursor(0, "ArrowLeft", 10, "loupe", 1)).toBe(0);
    expect(moveCursor(9, "ArrowRight", 10, "loupe", 1)).toBe(9);
    expect(moveCursor(3, "End", 10, "grid", 4)).toBe(9);
    expect(moveCursor(3, "Home", 10, "grid", 4)).toBe(0);
    expect(moveCursor(0, "PageDown", 100, "grid", 5, 4)).toBe(20);
    expect(moveCursor(0, "ArrowRight", 0, "grid", 5)).toBe(0);
  });
});

describe("gridLayout", () => {
  const shape = { targetCell: 240, gap: 8, aspect: 2 / 3, caption: 24 };

  it("fits whole cells into the width with 3:2 image boxes and a caption", () => {
    const layout = gridLayout(1000, 600, 0, 1000, shape);
    expect(layout.columns).toBe(4);
    expect(layout.cell).toBe(244);
    expect(layout.imageHeight).toBe(163);
    expect(layout.rowPitch).toBe(163 + 24 + 8);
    expect(layout.rows).toBe(250);
    expect(layout.firstRow).toBe(0);
    expect(layout.lastRow).toBeLessThan(10);
  });

  it("follows the scroll position", () => {
    const layout = gridLayout(1000, 600, 195 * 100, 1000, shape);
    expect(layout.firstRow).toBe(97);
    expect(layout.lastRow).toBeGreaterThan(100);
  });
});
