import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { fileUrl, type Photo } from "../api";
import { formatBytes } from "../lib/format";
import type { MarkChange } from "../lib/marks";
import {
  agreement,
  calibration,
  clearBursts,
  storeCalibration,
  storedCalibration,
  sweep,
  sweepAction,
  type SweepEntry
} from "../lib/triage";
import { t } from "../strings";
import { Picture } from "./Picture";

interface SweepProps {
  /** Every photo of the shoot with its marks as they are now, in capture order. */
  photos: Photo[];
  /** False while a dialog is in front: no key reaches it then. */
  active: boolean;
  previews: Map<string, string>;
  isReady: (photoId: string) => boolean;
  onWant: (photoIds: string[]) => void;
  /** Stores the marks as one change, so one undo takes them all back. */
  onCommit: (changes: MarkChange[]) => void;
  onUndo: () => void;
  onNotice: (message: string) => void;
  /** Back to the review by burst. */
  onClose: () => void;
}

interface Tile {
  photo: Photo;
  entry: SweepEntry;
  /** The first kept frame of its burst: it carries the burst's caption. */
  lead: boolean;
}

const CELL = 196;
const GAP = 10;

/**
 * The clear bursts on one sheet: only the frames each would keep. One look
 * finds a kept frame that should not be; X holds its burst back for the
 * review, and Enter confirms the rest together. It opens only once enough
 * clear bursts were reviewed one by one and their proposals mostly stood.
 */
export function Sweep({ photos, active, previews, isReady, onWant, onCommit, onUndo, onNotice, onClose }: SweepProps) {
  const [held, setHeld] = useState<Set<string>>(new Set());
  const [focus, setFocus] = useState(0);
  const [enlarged, setEnlarged] = useState(false);
  const plan = useMemo(() => sweep(photos, held), [photos, held]);
  // Opened by enough clear bursts reviewed one by one in this shoot, or by a
  // calibration that passed once before in any shoot.
  const [earlier] = useState(() => storedCalibration());
  const gate = useMemo(() => {
    const done = agreement(photos);
    const clear = clearBursts(photos);
    const here = calibration(done, clear);
    return { done, clear, ...here, open: here.open || earlier !== null };
  }, [photos, earlier]);
  // Kept the first time it passes, before any sweep: bursts confirmed
  // together count as unchanged and would flatter it.
  const kept = useRef(earlier !== null);
  useEffect(() => {
    if (kept.current || !calibration(gate.done, Infinity).open) return;
    storeCalibration(gate.done);
    kept.current = true;
  }, [gate.done.decided, gate.done.unchanged]);
  const tiles = useMemo<Tile[]>(
    () => plan.entries.flatMap((entry) => entry.kept.map((photo, index) => ({ photo, entry, lead: index === 0 }))),
    [plan.entries]
  );
  const at = Math.min(focus, Math.max(0, tiles.length - 1));
  const shown = tiles[at];

  const sheet = useRef<HTMLDivElement>(null);
  const [columns, setColumns] = useState(1);
  useLayoutEffect(() => {
    const element = sheet.current;
    if (!element) return;
    const observer = new ResizeObserver(([entry]) => {
      setColumns(Math.max(1, Math.floor((entry.contentRect.width + GAP) / (CELL + GAP))));
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, [gate.open]);

  // The sheet shows thumbnails only: a full preview is made for the frame
  // being enlarged, not for every tile around it.
  const wanted = enlarged && shown ? [shown.photo.id] : [];
  const wantedKey = wanted.join("|");
  useEffect(() => {
    onWant(wanted);
  }, [wantedKey]);

  useEffect(() => {
    sheet.current?.querySelector(".sweep-tile.is-focus")?.scrollIntoView({ block: "nearest" });
  }, [at, columns]);

  const onKey = (event: KeyboardEvent) => {
    if (event.target instanceof HTMLInputElement || event.target instanceof HTMLSelectElement) return;
    const action = sweepAction(event, active);
    if (!action) return;
    const move = (by: number) => setFocus(Math.min(Math.max(0, tiles.length - 1), Math.max(0, at + by)));
    switch (action) {
      case "undo":
        onUndo();
        break;
      case "escape":
        if (enlarged) setEnlarged(false);
        else onClose();
        break;
      case "confirm":
        if (!gate.open) break;
        if (plan.bursts === 0) {
          onNotice(t.sweep.allHeld);
          break;
        }
        onCommit(plan.changes);
        onNotice(t.sweep.done(plan.bursts));
        setHeld(new Set());
        onClose();
        break;
      case "hold":
        if (!shown) break;
        setHeld((value) => {
          const next = new Set(value);
          if (!next.delete(shown.entry.key)) next.add(shown.entry.key);
          return next;
        });
        break;
      case "enlarge":
        if (shown) setEnlarged((value) => !value);
        break;
      case "left":
        move(-1);
        break;
      case "right":
        move(1);
        break;
      case "up":
        move(-columns);
        break;
      case "down":
        move(columns);
        break;
    }
    event.preventDefault();
  };
  const keyHandler = useRef(onKey);
  keyHandler.current = onKey;
  useEffect(() => {
    const listener = (event: KeyboardEvent) => keyHandler.current(event);
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, []);

  if (gate.clear === 0) {
    return (
      <section className="review sweep" aria-label={t.sweep.title}>
        <div className="library-empty">
          <h1>{t.sweep.title}</h1>
          <p>{t.sweep.none}</p>
        </div>
      </section>
    );
  }

  if (!gate.open) {
    return (
      <section className="review sweep" aria-label={t.sweep.title}>
        <div className="library-empty">
          <h1>{t.sweep.title}</h1>
          <p>{t.sweep.locked(gate.need, gate.done.decided, gate.done.unchanged)}</p>
          {gate.done.decided >= gate.need && <p>{t.sweep.lockedRate(gate.rate)}</p>}
          <p className="faint">{t.sweep.lockedBack}</p>
        </div>
      </section>
    );
  }

  if (!shown) {
    return (
      <section className="review sweep" aria-label={t.sweep.title}>
        <div className="library-empty">
          <h1>{t.sweep.title}</h1>
          <p>{t.sweep.nothing}</p>
        </div>
      </section>
    );
  }

  return (
    <section className="review sweep" aria-label={t.sweep.title}>
      <header className="review-head">
        <span className="review-keeping">
          {t.sweep.summary(plan.bursts, plan.kept, plan.rejected, formatBytes(plan.rejectedBytes))}
        </span>
        {plan.held > 0 && <span className="faint">{t.sweep.held(plan.held)}</span>}
        {earlier && <span className="faint">{t.sweep.calibrated(earlier.decided, earlier.unchanged)}</span>}
      </header>
      {enlarged ? (
        <div className="review-stage">
          <Picture
            photo={shown.photo}
            previewPath={previews.get(shown.photo.id)}
            thumbPath={isReady(shown.photo.id) ? shown.photo.thumbPath : undefined}
            mode="whole"
            showBox
          />
          <div className="review-caption mono">
            <span>{shown.photo.fileName}</span>
            <span>{t.sweep.groupOf(shown.entry.kept.length, shown.entry.size)}</span>
          </div>
        </div>
      ) : (
        <div className="sweep-sheet" ref={sheet}>
          <p className="sweep-hint faint">{t.sweep.hint}</p>
          <div className="sweep-grid" style={{ gridTemplateColumns: `repeat(${columns}, ${CELL}px)`, gap: GAP }}>
            {tiles.map((tile, index) => {
              const classes = ["sweep-tile", index === at && "is-focus", tile.entry.held && "is-held", tile.lead && "is-lead"]
                .filter(Boolean)
                .join(" ");
              return (
                <button key={tile.photo.id} className={classes} tabIndex={-1} onClick={() => setFocus(index)} title={tile.photo.fileName}>
                  {isReady(tile.photo.id) ? (
                    <img src={fileUrl(tile.photo.thumbPath)} alt="" draggable={false} loading="lazy" decoding="async" />
                  ) : (
                    <span className="review-blank" />
                  )}
                  <span className="review-score mono">{tile.photo.subject?.score}</span>
                  {tile.lead && <span className="review-rank mono">{t.sweep.groupOf(tile.entry.kept.length, tile.entry.size)}</span>}
                  {tile.entry.held && <span className="review-way">{t.sweep.heldTag}</span>}
                </button>
              );
            })}
          </div>
        </div>
      )}
      <footer className="keys">
        <SweepKey caps={["Enter"]} label={t.sweep.keys.confirm} />
        <SweepKey caps={["X"]} label={t.sweep.keys.hold} />
        <SweepKey caps={["←", "→", "↑", "↓"]} label={t.sweep.keys.move} />
        <SweepKey caps={["Z"]} label={t.sweep.keys.enlarge} />
        <span className="key-rule" aria-hidden />
        <SweepKey caps={["Ctrl", "Z"]} label={t.keys.undo} />
        <SweepKey caps={["Esc"]} label={t.sweep.keys.back} />
      </footer>
    </section>
  );
}

function SweepKey({ caps, label }: { caps: string[]; label: string }) {
  return (
    <span className="key">
      {caps.map((cap) => (
        <kbd key={cap}>{cap}</kbd>
      ))}
      <span>{label}</span>
    </span>
  );
}
