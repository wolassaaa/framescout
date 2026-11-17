import { useLayoutEffect, useRef, useState, type CSSProperties } from "react";
import { fileUrl, type Photo } from "../api";
import { formatAperture, formatClock, formatShutter, frameNumber } from "../lib/format";
import { t } from "../strings";
import { markClasses, MarkSummary, Strike, Tick } from "./MarkGlyphs";

export const COMPARE_SLOTS = 4;

/** Displayed width / height, after EXIF rotation; 3:2 when unknown. */
function aspect(photo: Photo) {
  if (!photo.width || !photo.height) return 1.5;
  const turned = photo.orientation >= 5 && photo.orientation <= 8;
  return turned ? photo.height / photo.width : photo.width / photo.height;
}

const GAP = 18;
const CAPTION = 34;

/** Columns that make each frame largest in a box of this size. */
export function bestColumns(count: number, width: number, height: number, ratio = 1.5) {
  let best = { columns: count, area: 0 };
  for (let columns = 1; columns <= count; columns += 1) {
    const rows = Math.ceil(count / columns);
    const cellWidth = (width - GAP * (columns - 1)) / columns;
    const cellHeight = (height - GAP * (rows - 1)) / rows - CAPTION;
    const imageWidth = Math.max(0, Math.min(cellWidth, cellHeight * ratio));
    const area = imageWidth * (imageWidth / ratio);
    if (area > best.area + 1) best = { columns, area };
  }
  return best.columns;
}

/** The first frame shown so the focused one stays in view (second slot where possible). */
export function compareWindow(focus: number, count: number, slots = COMPARE_SLOTS) {
  const shown = Math.min(slots, count);
  const start = Math.min(Math.max(0, focus - 1), Math.max(0, count - shown));
  return { start, shown };
}

interface CompareProps {
  photos: Photo[];
  frames: Map<string, number>;
  focus: number;
  label: string;
  previews: Map<string, string>;
  isReady: (photoId: string) => boolean;
  onFocus: (index: number) => void;
  onOpen: (index: number) => void;
}

/** Up to four frames side by side; arrows move the pencil, P/X decide. */
export function Compare({ photos, frames, focus, label, previews, isReady, onFocus, onOpen }: CompareProps) {
  const { start, shown } = compareWindow(focus, photos.length);
  const visible = photos.slice(start, start + shown);
  const row = useRef<HTMLDivElement>(null);
  const [box, setBox] = useState({ width: 1200, height: 700 });
  useLayoutEffect(() => {
    const element = row.current;
    if (!element) return;
    const observer = new ResizeObserver(([entry]) =>
      setBox({ width: entry.contentRect.width, height: entry.contentRect.height })
    );
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  const ratio = visible.length ? visible.reduce((sum, photo) => sum + aspect(photo), 0) / visible.length : 1.5;
  const columns = bestColumns(shown, box.width, box.height, ratio);

  return (
    <div className="compare">
      <div className="compare-head mono">
        <span className="compare-label">{label}</span>
        <span className="faint">{t.compare.position(focus + 1, photos.length)}</span>
        <div className="compare-track" aria-hidden>
          {photos.map((photo, index) => (
            <i
              key={photo.id}
              className={[
                index === focus && "is-focus",
                index >= start && index < start + shown && "is-shown",
                markClasses(photo)
              ]
                .filter(Boolean)
                .join(" ")}
            />
          ))}
        </div>
      </div>
      <div
        className="compare-row"
        ref={row}
        style={{
          gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`,
          gridTemplateRows: `repeat(${Math.ceil(shown / columns)}, minmax(0, 1fr))`
        }}
      >
        {visible.map((photo, offset) => {
          const index = start + offset;
          const preview = previews.get(photo.id);
          const src = preview ? fileUrl(preview) : isReady(photo.id) ? fileUrl(photo.thumbPath) : undefined;
          const classes = ["compare-frame", index === focus && "is-focus", markClasses(photo)].filter(Boolean).join(" ");
          return (
            <figure
              key={photo.id}
              className={classes}
              onMouseDown={() => onFocus(index)}
              onDoubleClick={() => onOpen(index)}
            >
              <div className="compare-print" style={{ "--ar": aspect(photo) } as CSSProperties}>
                <div className="compare-photo">
                  {src && <img src={src} alt={photo.fileName} draggable={false} className={preview ? "" : "is-standin"} />}
                  {photo.flag === -1 && <Strike />}
                  {photo.flag === 1 && <Tick />}
                </div>
                <figcaption className="edge-print">
                  <span className="edge-number">{frameNumber(frames.get(photo.id) ?? index)}</span>
                  <span className="edge-time">{formatClock(photo.capturedAt)}</span>
                  <span className="faint">
                    {[formatShutter(photo.exposureTime), formatAperture(photo.aperture)].filter(Boolean).join(" ")}
                  </span>
                  <MarkSummary photo={photo} />
                </figcaption>
              </div>
            </figure>
          );
        })}
      </div>
    </div>
  );
}
