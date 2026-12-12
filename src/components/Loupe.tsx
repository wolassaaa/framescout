import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { fileUrl } from "../api";
import { formatAperture, formatClock, formatFocal, formatShutter, frameNumber, rawExtension } from "../lib/format";
import type { VisibleItem } from "../lib/filters";
import type { Suggestion } from "../lib/suggest";
import { flipMark } from "../lib/timing";
import { t } from "../strings";
import { markClasses, MarkSummary, Strike } from "./MarkGlyphs";
import { Picture } from "./Picture";
import { Readings } from "./Readings";

interface LoupeProps {
  items: VisibleItem[];
  total: number;
  cursor: number;
  previewPath: string | undefined;
  zoomed: boolean;
  /** Draw the subject's box over the frame (toggled with O). */
  showSubject: boolean;
  /** The scorer's tag for each frame. */
  picks: Map<string, Suggestion>;
  /** Show what the scorer read on the frame over its lower corner (toggled with D). */
  showReadings: boolean;
  isReady: (photoId: string) => boolean;
  onSelect: (index: number) => void;
  onToggleZoom: () => void;
}

const STRIP_RADIUS = 14;

/** One frame, edge to edge, with viewfinder-style readouts over the corners. */
export function Loupe({
  items,
  total,
  cursor,
  previewPath,
  zoomed,
  showSubject,
  picks,
  showReadings,
  isReady,
  onSelect,
  onToggleZoom
}: LoupeProps) {
  const item = items[cursor];
  const stage = useRef<HTMLDivElement>(null);
  const strip = useRef<HTMLDivElement>(null);
  const image = useRef<HTMLImageElement>(null);
  /** Where the picture sits in the stage, for the subject's box. Measured only while the box shows. */
  const [picture, setPicture] = useState<{ left: number; top: number; width: number; height: number } | null>(null);
  const subject = showSubject && previewPath && !zoomed ? item?.photo.subject : null;
  const wanted = Boolean(subject?.box);

  const measure = useCallback(() => {
    const element = image.current;
    setPicture(
      element && element.offsetWidth > 0
        ? { left: element.offsetLeft, top: element.offsetTop, width: element.offsetWidth, height: element.offsetHeight }
        : null
    );
  }, []);
  useLayoutEffect(() => {
    if (wanted) measure();
  }, [wanted, measure, item?.photo.id, previewPath, zoomed]);
  useEffect(() => {
    if (!wanted || !stage.current) return;
    const observer = new ResizeObserver(measure);
    observer.observe(stage.current);
    return () => observer.disconnect();
  }, [wanted, measure]);

  useEffect(() => {
    strip.current?.querySelector(".strip-frame.is-cursor")?.scrollIntoView({ block: "nearest", inline: "center" });
  }, [cursor]);

  if (!item) return null;
  const { photo } = item;
  // `elementtiming` makes the browser report when each image is first drawn;
  // flip times are measured from that. React's types do not know the attribute.
  const timed = (standin: boolean) => ({ elementtiming: flipMark(photo.id, standin) });
  const thumbUrl = isReady(photo.id) ? fileUrl(photo.thumbPath) : undefined;
  const start = Math.max(0, cursor - STRIP_RADIUS);
  const end = Math.min(items.length, cursor + STRIP_RADIUS + 1);
  const exposure = [formatShutter(photo.exposureTime), formatAperture(photo.aperture), photo.iso ? `ISO ${photo.iso}` : null, formatFocal(photo.focalLength)]
    .filter(Boolean);
  const raw = rawExtension(photo.rawPath);

  return (
    <div className="loupe">
      <div className={zoomed ? "loupe-stage is-zoomed" : "loupe-stage"} ref={stage} onDoubleClick={onToggleZoom}>
        {zoomed ? (
          // The camera's own JPEG, one pixel to one, starting on the subject.
          <Picture
            photo={photo}
            previewPath={previewPath}
            thumbPath={isReady(photo.id) ? photo.thumbPath : undefined}
            mode="full"
            showBox={showSubject}
            timing={flipMark(photo.id, !previewPath)}
          />
        ) : previewPath ? (
          <img
            key={photo.id}
            ref={image}
            className="loupe-image"
            src={fileUrl(previewPath)}
            alt={photo.fileName}
            draggable={false}
            onLoad={wanted ? measure : undefined}
            {...timed(false)}
          />
        ) : thumbUrl ? (
          <img
            key={`${photo.id}-t`}
            className="loupe-image is-standin"
            src={thumbUrl}
            alt={photo.fileName}
            draggable={false}
            {...timed(true)}
          />
        ) : null}

        {subject?.box && picture && (
          <div
            className="subject-box"
            style={{
              left: picture.left + subject.box[0] * picture.width,
              top: picture.top + subject.box[1] * picture.height,
              width: subject.box[2] * picture.width,
              height: subject.box[3] * picture.height
            }}
          >
            <span className="mono">
              {t.subject.category[subject.category]} {subject.score}
            </span>
          </div>
        )}

        {!zoomed && (
          <div className="viewfinder">
            <div className="vf-corner vf-top-left mono">
              <span className="vf-frame">{frameNumber(item.frame)}</span>
              <span className="faint">/ {total.toLocaleString()}</span>
              {item.stack > 1 && <span className="faint">{t.stackOf(item.stack)}</span>}
            </div>
            {(photo.flag !== 0 || photo.rating > 0 || photo.color) && (
              <div className={`vf-corner vf-top-right ${markClasses(photo)}`}>
                <MarkSummary photo={photo} />
              </div>
            )}
            {showReadings && (
              <div className="vf-corner vf-readings">
                <Readings photo={photo} picks={picks} />
              </div>
            )}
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
        {items.slice(start, end).map((entry, offset) => {
          const index = start + offset;
          const classes = ["strip-frame", index === cursor && "is-cursor", markClasses(entry.photo)].filter(Boolean).join(" ");
          return (
            <button
              key={entry.photo.id}
              className={classes}
              onClick={() => onSelect(index)}
              title={entry.photo.fileName}
              tabIndex={-1}
            >
              {isReady(entry.photo.id) ? <img src={fileUrl(entry.photo.thumbPath)} alt="" draggable={false} /> : <span />}
              {entry.photo.flag === -1 && <Strike />}
            </button>
          );
        })}
      </div>
    </div>
  );
}
