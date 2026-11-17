export type View = "grid" | "loupe";

export type NavKey = "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" | "Home" | "End" | "PageUp" | "PageDown";

/**
 * Where the cursor goes for a navigation key. In the grid, up/down move by a
 * row; in the loupe every key moves through the sequence.
 */
export function moveCursor(
  cursor: number,
  key: NavKey,
  count: number,
  view: View,
  columns: number,
  pageRows = 1
): number {
  if (count === 0) return 0;
  const step = view === "grid" ? Math.max(1, columns) : 1;
  const next = (() => {
    switch (key) {
      case "ArrowLeft":
        return cursor - 1;
      case "ArrowRight":
        return cursor + 1;
      case "ArrowUp":
        return view === "grid" ? cursor - step : cursor - 1;
      case "ArrowDown":
        return view === "grid" ? cursor + step : cursor + 1;
      case "PageUp":
        return cursor - step * Math.max(1, pageRows);
      case "PageDown":
        return cursor + step * Math.max(1, pageRows);
      case "Home":
        return 0;
      case "End":
        return count - 1;
    }
  })();
  return Math.min(count - 1, Math.max(0, next));
}

export interface GridLayout {
  columns: number;
  cell: number;
  rows: number;
  firstRow: number;
  lastRow: number;
}

/** Square cells that fill the width; only rows near the viewport render. */
export function gridLayout(
  width: number,
  height: number,
  scrollTop: number,
  count: number,
  targetCell: number,
  gap: number,
  overscanRows = 3
): GridLayout {
  const columns = Math.max(1, Math.floor((width + gap) / (targetCell + gap)));
  const cell = Math.max(1, Math.floor((width - gap * (columns - 1)) / columns));
  const rows = Math.ceil(count / columns);
  const pitch = cell + gap;
  const firstRow = Math.max(0, Math.floor(scrollTop / pitch) - overscanRows);
  const lastRow = Math.min(rows - 1, Math.ceil((scrollTop + height) / pitch) + overscanRows);
  return { columns, cell, rows, firstRow, lastRow };
}
