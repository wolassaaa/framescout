import { useEffect, useRef } from "react";
import { fileUrl } from "../api";
import type { StripFrame } from "../lib/filters";
import { frameNumber } from "../lib/format";
import { pickOf, type Pick, type Suggestion } from "../lib/suggest";
import { t } from "../strings";
import { QualityBadge } from "./Grid";
import { markClasses, Strike } from "./MarkGlyphs";

interface BurstStripProps {
  /** The burst of the frame under the cursor, in the order it was taken; empty for a frame on its own. */
  frames: StripFrame[];
  /** The frame under the cursor. */
  current: string | null;
  picks: Map<string, Suggestion>;
  isReady: (photoId: string) => boolean;
  /** Whether this burst is laid open in the grid. */
  open: boolean;
  /** Lay the burst open in the grid, or close it. */
  onToggle: () => void;
  /** A frame of the strip was clicked; `large` when it was clicked twice, to see it on its own. */
  onPick: (frame: StripFrame, large: boolean) => void;
}

const TAGS: Pick[] = ["best", "second", "spare", "drop"];

/**
 * What is behind the frame under the cursor: every frame of its burst, the
 * ones before it and after it, each with its tag and marks, whatever the
 * filters and the stacking hide. Frames the grid has no cell for are dimmed.
 */
export function BurstStrip({ frames, current, picks, isReady, open, onToggle, onPick }: BurstStripProps) {
  const row = useRef<HTMLDivElement>(null);
  useEffect(() => {
    // Centres the cursor's frame by moving the row alone: `scrollIntoView` would move the page with it.
    const strip = row.current;
    const frame = strip?.querySelector<HTMLElement>(".burst-frame.is-cursor");
    if (strip && frame) strip.scrollLeft = frame.offsetLeft - (strip.clientWidth - frame.offsetWidth) / 2;
  }, [current, frames.length]);

  if (!frames.length)
    return (
      <div className="burst-strip is-empty">
        <span className="faint">{t.strip.alone}</span>
      </div>
    );

  const tally = TAGS.map((tag) => ({ tag, count: frames.filter((frame) => pickOf(frame.photo, picks) === tag).length })).filter(
    (entry) => entry.count > 0
  );
  const at = frames.findIndex((frame) => frame.photo.id === current);

  return (
    <div className="burst-strip">
      <div className="burst-strip-head">
        <strong>{at >= 0 ? t.strip.title(frames.length, at + 1) : t.strip.size(frames.length)}</strong>
        <span className="mono">
          {tally.map((entry) => (
            <span key={entry.tag} className={`burst-tally is-pick-${entry.tag}`}>
              {t.strip.tally(t.quality.pick[entry.tag], entry.count)}
            </span>
          ))}
        </span>
        <span className="burst-strip-actions">
          <button className="text-button" onClick={onToggle} title={t.strip.toggleTitle} tabIndex={-1}>
            {open ? t.strip.close : t.strip.open}
          </button>
          <span className="faint">{t.strip.hint}</span>
        </span>
      </div>
      <div className="burst-strip-frames" ref={row}>
        {frames.map((frame) => {
          const { photo } = frame;
          const classes = [
            "burst-frame",
            photo.id === current && "is-cursor",
            !frame.shown && "is-behind",
            markClasses(photo)
          ]
            .filter(Boolean)
            .join(" ");
          return (
            <button
              key={photo.id}
              className={classes}
              onClick={() => onPick(frame, false)}
              onDoubleClick={() => onPick(frame, true)}
              title={frame.shown ? photo.fileName : t.strip.behind(photo.fileName)}
              tabIndex={-1}
            >
              {isReady(photo.id) ? <img src={fileUrl(photo.thumbPath)} alt="" draggable={false} /> : <span className="burst-frame-blank" />}
              {photo.flag === -1 && <Strike />}
              <QualityBadge photo={photo} picks={picks} />
              <span className="burst-frame-number mono">{frameNumber(frame.frame)}</span>
            </button>
          );
        })}
      </div>
    </div>
  );
}
