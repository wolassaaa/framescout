import { useEffect, useRef } from "react";
import { fileUrl, type Photo } from "../api";
import { formatAperture, formatClock, formatFocal, formatShutter, frameNumber, rawExtension } from "../lib/format";

interface LoupeProps {
  photos: Photo[];
  cursor: number;
  previewPath: string | undefined;
  zoomed: boolean;
  isReady: (photoId: string) => boolean;
  onSelect: (index: number) => void;
  onToggleZoom: () => void;
}

const STRIP_RADIUS = 14;

/** One frame, edge to edge, with viewfinder-style readouts over the corners. */
export function Loupe({ photos, cursor, previewPath, zoomed, isReady, onSelect, onToggleZoom }: LoupeProps) {
  const photo = photos[cursor];
  const stage = useRef<HTMLDivElement>(null);
  const strip = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const element = stage.current;
    if (!element || !zoomed) return;
    element.scrollLeft = (element.scrollWidth - element.clientWidth) / 2;
    element.scrollTop = (element.scrollHeight - element.clientHeight) / 2;
  }, [zoomed, previewPath]);

  useEffect(() => {
    strip.current?.querySelector(".strip-frame.is-cursor")?.scrollIntoView({ block: "nearest", inline: "center" });
  }, [cursor]);

  if (!photo) return null;
  const thumbUrl = isReady(photo.id) ? fileUrl(photo.thumbPath) : undefined;
  const start = Math.max(0, cursor - STRIP_RADIUS);
  const end = Math.min(photos.length, cursor + STRIP_RADIUS + 1);
  const exposure = [formatShutter(photo.exposureTime), formatAperture(photo.aperture), photo.iso ? `ISO ${photo.iso}` : null, formatFocal(photo.focalLength)]
    .filter(Boolean);
  const raw = rawExtension(photo.rawPath);

  return (
    <div className="loupe">
      <div className={zoomed ? "loupe-stage is-zoomed" : "loupe-stage"} ref={stage} onDoubleClick={onToggleZoom}>
        {previewPath ? (
          <img key={photo.id} className="loupe-image" src={fileUrl(previewPath)} alt={photo.fileName} draggable={false} />
        ) : thumbUrl ? (
          <img key={`${photo.id}-t`} className="loupe-image is-standin" src={thumbUrl} alt={photo.fileName} draggable={false} />
        ) : null}

        {!zoomed && (
          <div className="viewfinder">
            <div className="vf-corner vf-top-left mono">
              <span className="vf-frame">{frameNumber(cursor)}</span>
              <span className="faint">/ {photos.length.toLocaleString()}</span>
            </div>
            <div className="vf-corner vf-bottom-left mono">
              {exposure.map((value) => (
                <span key={value}>{value}</span>
              ))}
            </div>
            <div className="vf-corner vf-bottom-right mono">
              <span>{photo.fileName}</span>
              {raw && <span className="vf-raw">{raw}</span>}
              <span className="faint">{formatClock(photo.capturedAt)}</span>
            </div>
          </div>
        )}
      </div>

      <div className="strip" ref={strip}>
        {photos.slice(start, end).map((item, offset) => {
          const index = start + offset;
          return (
            <button
              key={item.id}
              className={index === cursor ? "strip-frame is-cursor" : "strip-frame"}
              onClick={() => onSelect(index)}
              title={item.fileName}
              tabIndex={-1}
            >
              {isReady(item.id) ? <img src={fileUrl(item.thumbPath)} alt="" draggable={false} /> : <span />}
            </button>
          );
        })}
      </div>
    </div>
  );
}
