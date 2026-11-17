import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { fileUrl, type Photo } from "../api";
import { formatClock, frameNumber, rawExtension } from "../lib/format";
import { gridLayout, type GridShape } from "../lib/navigation";

interface GridProps {
  photos: Photo[];
  cursor: number;
  cellSize: number;
  isReady: (photoId: string) => boolean;
  onSelect: (index: number) => void;
  onOpen: (index: number) => void;
  onLayout: (columns: number, pageRows: number) => void;
}

const PADDING = 28;

/** A contact sheet: 3:2 frames with an edge-print caption under each one. */
export function Grid({ photos, cursor, cellSize, isReady, onSelect, onOpen, onLayout }: GridProps) {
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

  const layout = gridLayout(size.width, size.height, Math.max(0, scrollTop - PADDING), photos.length, shape);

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
      const photo = photos[index];
      if (!photo) break;
      const raw = rawExtension(photo.rawPath);
      cells.push(
        <figure
          key={photo.id}
          className={index === cursor ? "frame is-cursor" : "frame"}
          style={{
            width: layout.cell,
            transform: `translate(${column * (layout.cell + shape.gap)}px, ${row * layout.rowPitch}px)`
          }}
          onMouseDown={() => onSelect(index)}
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
          </div>
          <figcaption className="edge-print">
            <span className="edge-number">{frameNumber(index)}</span>
            <span className="edge-time">{formatClock(photo.capturedAt) ?? photo.fileName}</span>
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
