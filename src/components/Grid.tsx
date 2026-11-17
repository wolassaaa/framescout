import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { fileUrl, type Photo } from "../api";
import { gridLayout } from "../lib/navigation";
import { rawExtension } from "../lib/format";

const GAP = 6;

interface GridProps {
  photos: Photo[];
  cursor: number;
  cellSize: number;
  isReady: (photoId: string) => boolean;
  onSelect: (index: number) => void;
  onOpen: (index: number) => void;
  onLayout: (columns: number, pageRows: number) => void;
}

export function Grid({ photos, cursor, cellSize, isReady, onSelect, onOpen, onLayout }: GridProps) {
  const scroller = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ width: 0, height: 0 });
  const [scrollTop, setScrollTop] = useState(0);

  useLayoutEffect(() => {
    const element = scroller.current;
    if (!element) return;
    const observer = new ResizeObserver(([entry]) => {
      setSize({ width: entry.contentRect.width, height: entry.contentRect.height });
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const layout = gridLayout(size.width, size.height, scrollTop, photos.length, cellSize, GAP);
  const pitch = layout.cell + GAP;

  useEffect(() => {
    onLayout(layout.columns, Math.max(1, Math.floor(size.height / pitch)));
  }, [layout.columns, size.height, pitch, onLayout]);

  // Keep the cursor visible when it moves by keyboard.
  useEffect(() => {
    const element = scroller.current;
    if (!element || size.width === 0) return;
    const top = Math.floor(cursor / layout.columns) * pitch;
    if (top < element.scrollTop) element.scrollTop = top;
    else if (top + pitch > element.scrollTop + element.clientHeight) element.scrollTop = top + pitch - element.clientHeight;
  }, [cursor, layout.columns, pitch, size.width]);

  const cells = [];
  for (let row = layout.firstRow; row <= layout.lastRow; row += 1) {
    for (let column = 0; column < layout.columns; column += 1) {
      const index = row * layout.columns + column;
      const photo = photos[index];
      if (!photo) break;
      const raw = rawExtension(photo.rawPath);
      cells.push(
        <div
          key={photo.id}
          className={index === cursor ? "cell selected" : "cell"}
          style={{ width: layout.cell, height: layout.cell, transform: `translate(${column * pitch}px, ${row * pitch}px)` }}
          onClick={() => onSelect(index)}
          onDoubleClick={() => onOpen(index)}
        >
          {isReady(photo.id) ? (
            <img src={fileUrl(photo.thumbPath)} alt={photo.fileName} draggable={false} decoding="async" />
          ) : (
            <div className="cell-placeholder" />
          )}
          <div className="cell-caption">
            <span>{photo.fileName}</span>
            {raw && <span className="badge">{raw}</span>}
          </div>
        </div>
      );
    }
  }

  return (
    <div className="grid-scroller" ref={scroller} onScroll={(event) => setScrollTop(event.currentTarget.scrollTop)}>
      <div className="grid-canvas" style={{ height: Math.max(0, layout.rows * pitch - GAP) }}>
        {cells}
      </div>
    </div>
  );
}
