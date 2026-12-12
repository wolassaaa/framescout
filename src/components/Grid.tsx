import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { fileUrl, type Photo } from "../api";
import { formatClock, frameNumber, rawExtension } from "../lib/format";
import type { VisibleItem } from "../lib/filters";
import { gridLayout, type GridShape } from "../lib/navigation";
import { suggestionStands } from "../lib/sharpness";
import { pickOf, type Suggestion } from "../lib/suggest";
import { t } from "../strings";
import { ColorDot, markClasses, Stars, Strike, Tick } from "./MarkGlyphs";

export interface PointerIntent {
  range: boolean;
  toggle: boolean;
}

interface GridProps {
  items: VisibleItem[];
  cursor: number;
  selection: Set<string>;
  cellSize: number;
  isReady: (photoId: string) => boolean;
  /** The scorer's tag for each frame. */
  picks: Map<string, Suggestion>;
  onSelect: (index: number, intent: PointerIntent) => void;
  onOpen: (index: number) => void;
  /** Lay the burst of this cell open in place, or close it again. */
  onStack: (index: number) => void;
  onLayout: (columns: number, pageRows: number) => void;
}

const PADDING = 28;

/**
 * The scorer's tag on a frame (best of its burst, one to keep with it, a
 * spare, one to drop), else the quick pass's doubt. No spare or drop tag on
 * a frame the person has kept.
 */
export function QualityBadge({ photo, picks }: { photo: Photo; picks: Map<string, Suggestion> }) {
  const score = photo.score;
  const reasons = score ? score.reasons.map((reason) => t.quality.reasons[reason]).join(t.listJoin) : "";
  const measured = score ? `${t.quality.sharpness} ${Math.round(score.sharpness)}${reasons ? ` · ${reasons}` : ""}` : "";
  const pick = pickOf(photo, picks);
  const suggestion = picks.get(photo.id);
  if (pick && suggestion) {
    const names = suggestion.measures.map((measure) => t.measures[measure]);
    const said = suggestion.sharp && suggestion.by ? t.review.sharpBy[suggestion.by][suggestion.sharp] : "";
    const why = t.quality.pickWhy(pick, suggestion.rank, suggestion.size, names, suggestion.off, suggestion.sharp, said);
    const blurred = pick === "drop" && suggestion.sharp === "blurred";
    const unsure = (pick === "best" || pick === "second") && suggestion.sharp === "soft";
    return (
      <span
        className={`quality-badge is-pick-${pick}${unsure ? " is-unsure" : ""}`}
        title={measured ? `${why} · ${measured}` : why}
      >
        {blurred ? t.quality.blurredTag : t.quality.pick[pick]}
        {unsure && t.quality.unsureMark}
      </span>
    );
  }
  if (score && suggestionStands(photo) && score.verdict === "review")
    return (
      <span className="quality-badge is-review" title={measured}>
        {t.quality.badge.review}
      </span>
    );
  return null;
}

/** A contact sheet: 3:2 frames with an edge-print caption under each one. */
export function Grid({ items, cursor, selection, cellSize, isReady, picks, onSelect, onOpen, onStack, onLayout }: GridProps) {
  const opened = items.reduce((count, item) => count + (item.open ? 1 : 0), 0);
  const scroller = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ width: 0, height: 0 });
  const [scrollTop, setScrollTop] = useState(0);
  const shape: GridShape = { targetCell: cellSize, gap: 14, aspect: 2 / 3, caption: 26 };

  useLayoutEffect(() => {
    const element = scroller.current;
    if (!element) return;
    const observer = new ResizeObserver(([entry]) => {
      setSize({ width: entry.contentRect.width, height: entry.contentRect.height });
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const layout = gridLayout(size.width, size.height, Math.max(0, scrollTop - PADDING), items.length, shape);

  useEffect(() => {
    onLayout(layout.columns, Math.max(1, Math.floor(size.height / layout.rowPitch)));
  }, [layout.columns, layout.rowPitch, size.height, onLayout]);

  // Keep the cursor in view when it moves by keyboard.
  useEffect(() => {
    const element = scroller.current;
    if (!element || size.width === 0) return;
    const top = PADDING + Math.floor(cursor / layout.columns) * layout.rowPitch;
    const bottom = top + layout.rowPitch;
    if (top - PADDING < element.scrollTop) element.scrollTop = top - PADDING;
    else if (bottom + PADDING > element.scrollTop + element.clientHeight)
      element.scrollTop = bottom + PADDING - element.clientHeight;
  }, [cursor, layout.columns, layout.rowPitch, size.width]);

  const cells = [];
  for (let row = layout.firstRow; row <= layout.lastRow; row += 1) {
    for (let column = 0; column < layout.columns; column += 1) {
      const index = row * layout.columns + column;
      const item = items[index];
      if (!item) break;
      const { photo } = item;
      const raw = rawExtension(photo.rawPath);
      const classes = [
        "frame",
        index === cursor && "is-cursor",
        selection.has(photo.id) && "is-selected",
        item.stack > 1 && "is-stack",
        item.open && "is-open",
        markClasses(photo)
      ]
        .filter(Boolean)
        .join(" ");
      cells.push(
        <figure
          key={photo.id}
          className={classes}
          style={{
            width: layout.cell,
            transform: `translate(${column * (layout.cell + shape.gap)}px, ${row * layout.rowPitch}px)`
          }}
          onMouseDown={(event) => {
            if (event.button !== 0) return;
            onSelect(index, { range: event.shiftKey, toggle: event.ctrlKey || event.metaKey });
          }}
          onDoubleClick={() => onOpen(index)}
        >
          <div className="frame-image" style={{ height: layout.imageHeight }}>
            {isReady(photo.id) ? (
              <img
                src={fileUrl(photo.thumbPath)}
                alt={photo.fileName}
                draggable={false}
                decoding="async"
                onLoad={(event) => event.currentTarget.classList.add("loaded")}
              />
            ) : (
              <span className="frame-pending" />
            )}
            {photo.flag === -1 && <Strike />}
            {photo.flag === 1 && <Tick />}
            {(item.stack > 1 || (item.open && !items[index - 1]?.open)) && (
              // The pile's count opens the burst in place; on the first frame of an opened burst it closes it.
              <button
                className={item.open ? "stack-count mono is-open" : "stack-count mono"}
                title={item.open ? t.strip.collapse(opened) : t.strip.expand(item.stack)}
                tabIndex={-1}
                onMouseDown={(event) => event.stopPropagation()}
                onDoubleClick={(event) => event.stopPropagation()}
                onClick={() => onStack(index)}
              >
                {item.open ? opened : item.stack}
              </button>
            )}
            <QualityBadge photo={photo} picks={picks} />
          </div>
          <figcaption className="edge-print">
            <ColorDot color={photo.color} />
            <span className="edge-number">{frameNumber(item.frame)}</span>
            <span className="edge-time">{formatClock(photo.capturedAt) ?? photo.fileName}</span>
            <Stars rating={photo.rating} />
            {raw && <span className="edge-raw">{raw}</span>}
          </figcaption>
        </figure>
      );
    }
  }

  return (
    <div className="sheet" ref={scroller} onScroll={(event) => setScrollTop(event.currentTarget.scrollTop)}>
      <div className="sheet-canvas" style={{ height: Math.max(0, layout.rows * layout.rowPitch - shape.gap) }}>
        {cells}
      </div>
    </div>
  );
}
