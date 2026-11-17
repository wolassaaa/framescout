import type { Photo } from "../api";
import { t } from "../strings";

/** A grease-pencil stroke across a rejected frame, the way a contact sheet is crossed out. */
export function Strike() {
  return (
    <svg className="strike" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden>
      <path d="M7 91 C 30 70, 62 36, 93 8" vectorEffect="non-scaling-stroke" />
    </svg>
  );
}

export function Tick() {
  return (
    <span className="tick" aria-label={t.marks.kept}>
      <svg viewBox="0 0 16 16" aria-hidden>
        <path d="M3 8.6 L6.6 12 L13 4" />
      </svg>
    </span>
  );
}

export function Stars({ rating }: { rating: number }) {
  if (!rating) return null;
  return (
    <span className="stars" aria-label={`${rating} ★`}>
      {"★".repeat(rating)}
    </span>
  );
}

export function ColorDot({ color }: { color: string | null }) {
  if (!color) return null;
  return <i className={`color-dot label-${color}`} aria-label={t.marks.colors[color] ?? color} />;
}

/** Flag word, stars and colour together, for the loupe and compare readouts. */
export function MarkSummary({ photo }: { photo: Photo }) {
  if (!photo.flag && !photo.rating && !photo.color) return null;
  return (
    <span className="mark-summary">
      {photo.flag === 1 && <span className="flag-word is-kept">{t.marks.kept}</span>}
      {photo.flag === -1 && <span className="flag-word is-rejected">{t.marks.rejected}</span>}
      <Stars rating={photo.rating} />
      <ColorDot color={photo.color} />
    </span>
  );
}

export const markClasses = (photo: Photo) =>
  [photo.flag === 1 && "is-kept", photo.flag === -1 && "is-rejected"].filter(Boolean).join(" ");
