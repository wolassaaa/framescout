import { useEffect, useRef } from "react";
import { fileUrl, type Photo } from "../api";

interface LoupeProps {
  photos: Photo[];
  cursor: number;
  previewPath: string | undefined;
  zoomed: boolean;
  isReady: (photoId: string) => boolean;
  onSelect: (index: number) => void;
  onToggleZoom: () => void;
}

const STRIP_RADIUS = 12;

export function Loupe({ photos, cursor, previewPath, zoomed, isReady, onSelect, onToggleZoom }: LoupeProps) {
  const photo = photos[cursor];
  const stage = useRef<HTMLDivElement>(null);
  const strip = useRef<HTMLDivElement>(null);

  // Centre the zoomed image so the first look lands on the middle of the frame.
  useEffect(() => {
    const element = stage.current;
    if (!element || !zoomed) return;
    element.scrollLeft = (element.scrollWidth - element.clientWidth) / 2;
    element.scrollTop = (element.scrollHeight - element.clientHeight) / 2;
  }, [zoomed, previewPath]);

  useEffect(() => {
    strip.current?.querySelector(".strip-item.selected")?.scrollIntoView({ block: "nearest", inline: "center" });
  }, [cursor]);

  if (!photo) return null;
  const thumbUrl = isReady(photo.id) ? fileUrl(photo.thumbPath) : undefined;
  const start = Math.max(0, cursor - STRIP_RADIUS);
  const end = Math.min(photos.length, cursor + STRIP_RADIUS + 1);

  return (
    <div className="loupe">
      <div className={zoomed ? "loupe-stage zoomed" : "loupe-stage"} ref={stage} onDoubleClick={onToggleZoom}>
        {/* The thumbnail shows instantly; the preview replaces it when ready. */}
        {previewPath ? (
          <img key={photo.id} className="loupe-image" src={fileUrl(previewPath)} alt={photo.fileName} draggable={false} />
        ) : thumbUrl ? (
          <img key={`${photo.id}-thumb`} className="loupe-image placeholder" src={thumbUrl} alt={photo.fileName} draggable={false} />
        ) : (
          <div className="loupe-empty" />
        )}
      </div>
      <div className="strip" ref={strip}>
        {photos.slice(start, end).map((item, offset) => {
          const index = start + offset;
          return (
            <button
              key={item.id}
              className={index === cursor ? "strip-item selected" : "strip-item"}
              onClick={() => onSelect(index)}
              title={item.fileName}
            >
              {isReady(item.id) ? <img src={fileUrl(item.thumbPath)} alt="" draggable={false} /> : <span />}
            </button>
          );
        })}
      </div>
    </div>
  );
}
