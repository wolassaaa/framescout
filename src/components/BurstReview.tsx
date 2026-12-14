import { useEffect, useMemo, useRef, useState } from "react";
import { fileUrl, type Photo } from "../api";
import {
  burstHolding,
  burstsOf,
  confirmBurst,
  decided,
  enterAction,
  moveLine,
  opened,
  outcome,
  reviewAction,
  standing,
  type Manual,
  type Opened
} from "../lib/burstReview";
import type { MarkChange } from "../lib/marks";
import { howSharp, rankBurst, sharpLooks, worstLook, type Sharp, type SharpRead } from "../lib/rank";
import { costliest } from "../lib/subject";
import { GOOD_SCORE, recordReview, triage } from "../lib/triage";
import { t } from "../strings";
import { Picture, type PictureMode } from "./Picture";

interface BurstReviewProps {
  /** Every photo of the shoot with its marks as they are now, in capture order. */
  photos: Photo[];
  /** The review opens on this photo's burst. */
  startAt: string | null;
  /** Each car photo's collection (`triage.carGroups`): tells a burst of several cars. Empty until worked out. */
  groups: ReadonlyMap<string, string>;
  /** False while a dialog is in front of the review: no key reaches it then. */
  active: boolean;
  previews: Map<string, string>;
  isReady: (photoId: string) => boolean;
  /** The photos whose previews should be made ready, most wanted first. */
  onWant: (photoIds: string[]) => void;
  /** Stores a burst's marks as one change, so one undo takes it back. */
  onCommit: (changes: MarkChange[]) => void;
  /** Undoes the last change; returns the photos it put back, or null when there was none. */
  onUndo: () => string[] | null;
  onNotice: (message: string) => void;
  /** Back to the sheet, on this photo. */
  onClose: (photoId: string | null) => void;
  /** To the clear bursts on one sheet. */
  onSweep: () => void;
}

/** A frame's weighted mean of its looks, out of 100, as the list shows it. */
function valueShown(value: number | null | undefined): string {
  return typeof value === "number" ? String(Math.round(value * 100)) : "–";
}

/** A look's number as it is shown: the judge's chance out of 100, the edge measures to one decimal. */
export function lookNumber(look: SharpRead): string {
  return look.look === "judge" ? String(Math.round(look.value * 100)) : look.value.toFixed(1);
}

/** How sharp the frame is, as the worst look's words and every look's number; null when unknown. */
function sharpOf(photo: Photo): { sharp: Sharp; text: string } | null {
  const worst = worstLook(photo);
  if (!worst) return null;
  const numbers = sharpLooks(photo).map((look) => t.review.lookValue[look.look](lookNumber(look)));
  return { sharp: worst.sharp, text: [t.review.sharpBy[worst.look][worst.sharp], ...numbers].join(" · ") };
}

/** A frame's three looks as text: sharpness at the AF points, detector score, sharpest part. */
function looksOf(photo: Photo): string {
  const number = (value: number | null | undefined) =>
    typeof value === "number" ? Math.round(value).toLocaleString() : "–";
  return t.review.looks(number(photo.score?.focus), number(photo.subject?.score), number(photo.score?.sharpness));
}

/**
 * Culling a burst at a time: the frames of one burst ranked best first, the
 * first few preselected to keep. Enter confirms the burst (the preselected
 * and the ones kept by hand stay, the rest are rejected) and moves on. The
 * ranking only proposes: P and X decide a frame by hand, and that stands.
 */
export function BurstReview({
  photos,
  startAt,
  groups,
  active,
  previews,
  isReady,
  onWant,
  onCommit,
  onUndo,
  onNotice,
  onClose,
  onSweep
}: BurstReviewProps) {
  const bursts = useMemo(() => burstsOf(photos), [photos]);
  const [index, setIndex] = useState(() => {
    const all = burstsOf(photos);
    const start = all.findIndex((burst) => burst.some((photo) => photo.id === startAt));
    const open = all.findIndex((burst) => !decided(burst));
    return Math.max(0, start >= 0 ? start : open);
  });
  const at = Math.min(index, bursts.length - 1);
  const burst = bursts[at] ?? [];
  // The burst on show as it was opened (its order and how many are kept),
  // and what has been decided by hand since. Another burst here, whether the
  // user moved on or the shoot changed underneath (photos moved away by
  // finishing, frames added by a card import), is opened afresh.
  const now = useMemo(() => opened(burst), [burst]);
  const [held, setHeld] = useState<Review>(() => ({ ...now, touched: new Map() }));
  const review: Review = held.key === now.key ? held : { ...now, touched: new Map() };
  if (review !== held) setHeld(review);
  const [focusId, setFocusId] = useState<string | null>(startAt);
  const [mode, setMode] = useState<PictureMode>("subject");
  /** The burst whose first Enter warned that it would be rejected whole (`enterAction`). */
  const [warned, setWarned] = useState<string | null>(null);

  const { keep } = review;
  const ranking = useMemo(() => rankBurst(burst), [burst]);
  const [boxes, setBoxes] = useState(true);
  const order = useMemo(() => {
    const byId = new Map(burst.map((photo) => [photo.id, photo]));
    return review.order.flatMap((id) => byId.get(id) ?? []);
  }, [burst, review.order]);
  // What a frame is marked as is read as it is now, so undoing a confirmed
  // burst shows here at once.
  const manual = useMemo(() => standing(burst, review.touched), [burst, review.touched]);
  const focus = Math.max(0, order.findIndex((photo) => photo.id === focusId));
  const shown = order[focus];
  const kept = order.filter((photo, rank) => outcome(photo.id, rank, keep, manual) === "keep").length;

  /** Opens another burst as it stands: nothing preselected there carries over. */
  const go = (to: number) => {
    if (!bursts[to]) return false;
    setIndex(to);
    setFocusId(null);
    setMode("subject");
    setWarned(null);
    return true;
  };
  const warning = warned === review.key && kept === 0;

  // The frame on show first, then the rest of this burst and the start of the next.
  const wanted = [shown, ...order, ...(bursts[at + 1] ?? []).slice(0, 3)]
    .flatMap((photo) => (photo ? [photo.id] : []))
    .filter((id, place, ids) => ids.indexOf(id) === place)
    .slice(0, 12);
  const wantedKey = wanted.join("|");
  useEffect(() => {
    onWant(wanted);
  }, [wantedKey]);

  const onKey = (event: KeyboardEvent) => {
    if (event.target instanceof HTMLInputElement || event.target instanceof HTMLSelectElement) return;
    const action = reviewAction(event, active);
    if (!action) return;
    /** Decides the frame on show by hand; `null` lets it follow the preselection again. */
    const decide = (way: Manual | null) => {
      if (shown) setHeld({ ...review, touched: new Map(review.touched).set(shown.id, way) });
    };
    /** One more or one fewer kept (`moveLine`): the frame at the line follows it, unless kept for its stars. */
    const move = (by: 1 | -1) => {
      const moved = moveLine(order, keep, review.touched, by);
      if (moved) setHeld({ ...review, ...moved });
    };
    switch (action) {
      case "undo": {
        // Back to the burst the undo took back, not left on the one after it.
        const back = burstHolding(bursts, onUndo() ?? []);
        if (back >= 0 && back !== at) go(back);
        break;
      }
      case "confirm":
        if (enterAction(burst, kept, warned === review.key) === "warn") {
          setWarned(review.key);
          break;
        }
        // Counted before the marks land: only a burst nothing was marked in counts.
        recordReview(burst, review, order, keep, manual);
        onCommit(confirmBurst(order, keep, manual));
        if (!go(at + 1)) onNotice(t.review.last);
        break;
      case "next":
        if (!go(at + 1)) onNotice(t.review.last);
        break;
      case "previous":
        if (!go(at - 1)) onNotice(t.review.first);
        break;
      case "back":
        setFocusId(order[Math.max(0, focus - 1)]?.id ?? null);
        break;
      case "forward":
        setFocusId(order[Math.min(order.length - 1, focus + 1)]?.id ?? null);
        break;
      case "fewer":
        move(-1);
        break;
      case "more":
        move(1);
        break;
      case "keep":
        decide("keep");
        break;
      case "reject":
        decide("reject");
        break;
      case "auto":
        decide(null);
        break;
      case "full":
        setMode((value) => (value === "full" ? "subject" : "full"));
        break;
      case "whole":
        setMode((value) => (value === "whole" ? "subject" : "whole"));
        break;
      case "escape":
        if (mode === "full") setMode("subject");
        else onClose(shown?.id ?? null);
        break;
      case "sweep":
        onSweep();
        break;
      case "boxes":
        setBoxes((value) => !value);
        break;
    }
    event.preventDefault();
  };
  // One listener that always calls the latest handler.
  const keyHandler = useRef(onKey);
  keyHandler.current = onKey;
  useEffect(() => {
    const listener = (event: KeyboardEvent) => keyHandler.current(event);
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, []);

  const list = useRef<HTMLDivElement>(null);
  useEffect(() => {
    list.current?.querySelector(".review-frame.is-focus")?.scrollIntoView({ block: "nearest" });
  }, [shown?.id]);

  if (!shown) {
    return (
      <div className="library-empty">
        <h1>{t.review.nothing}</h1>
      </div>
    );
  }
  const reasons = shown.subject ? costliest(shown.subject) : [];
  // Judged as if nothing were marked, so the reason stays while the burst is reviewed.
  const judged = triage(burst, false, groups);
  const doubt = judged.clear ? null : judged.why === "weak" ? t.review.doubt.weak(GOOD_SCORE) : t.review.doubt[judged.why];

  return (
    <section className="review" aria-label={t.review.title}>
      <header className="review-head">
        <span className="review-position mono">{t.review.position(at + 1, bursts.length)}</span>
        <span className="faint">{t.review.decided(bursts.filter(decided).length)}</span>
        <span className="review-keeping">{order.length > 1 ? t.review.keeping(order.length, kept) : t.review.single(kept > 0)}</span>
        <span className="faint">{t.review.by(review.measures.map((measure) => t.measures[measure]))}</span>
        {burst.length > 1 && <span className={doubt ? "review-doubt" : "faint"}>{doubt ?? t.review.clear}</span>}
        {warning && (
          <strong className="review-warning" role="alert">
            {t.review.wholeBurst(order.length)}
          </strong>
        )}
      </header>
      <div className="review-body">
        <div className="review-stage">
          <Picture
            photo={shown}
            previewPath={previews.get(shown.id)}
            thumbPath={isReady(shown.id) ? shown.thumbPath : undefined}
            mode={mode}
            showBox={boxes && mode !== "full"}
          />
          <div className="review-caption mono">
            <span>{shown.fileName}</span>
            <span>{looksOf(shown)}</span>
            {sharpOf(shown) && (
              <span className={sharpOf(shown)!.sharp === "sharp" ? "" : "review-doubt"}>{sharpOf(shown)!.text}</span>
            )}
            {ranking.off.has(shown.id) && <span className="review-doubt">{t.review.focusOff}</span>}
            {shown.subject && (
              <span>
                {t.subject.category[shown.subject.category]} {t.subject.score(shown.subject.score)}
              </span>
            )}
            {reasons.map((part) => (
              <span key={part.part} className="faint">
                {t.subject.parts[part.part]} −{Math.round(part.lost)}
              </span>
            ))}
          </div>
        </div>
        <div className="review-list" ref={list}>
          {order.map((photo, rank) => {
            const way = outcome(photo.id, rank, keep, manual);
            const classes = [
              "review-frame",
              photo.id === shown.id && "is-focus",
              way === "keep" ? "is-kept" : "is-rejected",
              manual.has(photo.id) && "is-manual"
            ]
              .filter(Boolean)
              .join(" ");
            return (
              <button
                key={photo.id}
                className={classes}
                onClick={() => setFocusId(photo.id)}
                tabIndex={-1}
                title={`${photo.fileName} · ${looksOf(photo)}`}
              >
                {isReady(photo.id) ? <img src={fileUrl(photo.thumbPath)} alt="" draggable={false} /> : <span className="review-blank" />}
                <span className="review-rank mono">{rank + 1}</span>
                <span className="review-score mono">
                  {valueShown(ranking.value.get(photo.id))}
                  {howSharp(photo) === "blurred" && <b className="review-blur"> {t.quality.blurredTag}</b>}
                  {howSharp(photo) === "soft" && (
                    <b className="review-soft">
                      {" "}
                      {worstLook(photo)?.look === "judge" ? t.quality.doubtTag : t.quality.softTag}
                    </b>
                  )}
                </span>
                <span className="review-way">
                  {way === "keep" ? t.review.keep : t.review.reject}
                  {manual.has(photo.id) && <i aria-label={t.review.byHand} />}
                </span>
              </button>
            );
          })}
        </div>
      </div>
      <footer className="keys">
        <ReviewKey caps={["Enter"]} label={t.review.keys.confirm} />
        <ReviewKey caps={["[", "]"]} label={t.review.keys.fewerMore} />
        <ReviewKey caps={["←", "→"]} label={t.review.keys.move} />
        <ReviewKey caps={["P"]} label={t.review.keys.keepOne} />
        <ReviewKey caps={["X"]} label={t.review.keys.rejectOne} />
        <ReviewKey caps={["U"]} label={t.review.keys.auto} />
        <span className="key-rule" aria-hidden />
        <ReviewKey caps={["Tab"]} label={t.review.keys.skip} />
        <ReviewKey caps={["Z"]} label={t.review.keys.full} />
        <ReviewKey caps={[t.review.keys.space]} label={t.review.keys.whole} />
        <ReviewKey caps={["A"]} label={t.review.keys.sweep} />
        <ReviewKey caps={["O"]} label={t.review.keys.boxes} />
        <ReviewKey caps={["Ctrl", "Z"]} label={t.keys.undo} />
        <ReviewKey caps={["Esc"]} label={t.review.keys.back} />
      </footer>
    </section>
  );
}

/** A burst as it was opened, and what was decided by hand in it since. */
interface Review extends Opened {
  touched: Map<string, Manual | null>;
}

function ReviewKey({ caps, label }: { caps: string[]; label: string }) {
  return (
    <span className="key">
      {caps.map((cap) => (
        <kbd key={cap}>{cap}</kbd>
      ))}
      <span>{label}</span>
    </span>
  );
}
