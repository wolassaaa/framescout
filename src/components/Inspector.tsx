import type { Photo } from "../api";
import { formatAperture, formatBytes, formatCaptured, formatFocal, formatShutter, rawExtension } from "../lib/format";
import { shareOfBest, type BurstBest } from "../lib/sharpness";
import { TARGET_MS, type FlipSummary } from "../lib/timing";
import { t } from "../strings";

interface InspectorProps {
  photo: Photo | undefined;
  /** The sharpest frame of the photo's burst, if it is in one. */
  best: BurstBest | undefined;
  /** Measured flip times in the loupe; null before the first flip. */
  flips: FlipSummary | null;
  onResetFlips: () => void;
  onClose: () => void;
}

/** A sheet that slides over the right edge; toggled with I. */
export function Inspector({ photo, best, flips, onResetFlips, onClose }: InspectorProps) {
  if (!photo) return null;
  const score = photo.score;
  const share = shareOfBest(photo, best);
  const exposure = [formatShutter(photo.exposureTime), formatAperture(photo.aperture), photo.iso ? `ISO ${photo.iso}` : null]
    .filter(Boolean)
    .join("   ");
  const raw = rawExtension(photo.rawPath);
  const folder = photo.jpegPath.replace(/[\\/][^\\/]*$/, "");
  const rows: Array<[string, string | null]> = [
    [t.inspector.captured, formatCaptured(photo.capturedAt)],
    [t.inspector.camera, photo.camera],
    [t.inspector.lens, photo.lens],
    [t.inspector.exposure, [exposure, formatFocal(photo.focalLength)].filter(Boolean).join("   ") || null],
    [t.inspector.dimensions, photo.width && photo.height ? `${photo.width} × ${photo.height}` : null],
    [t.inspector.size, formatBytes(photo.fileSize)],
    [t.inspector.folder, folder]
  ];

  return (
    <aside className="inspector" aria-label={t.inspector.title}>
      <header>
        <span className="inspector-name">{photo.fileName}</span>
        <button className="icon-button" onClick={onClose} aria-label={t.dismiss}>
          ×
        </button>
      </header>
      <div className={raw ? "pair-tag is-paired" : "pair-tag"}>
        <span className="pair-dot" />
        {raw ? `JPEG + ${raw}` : t.inspector.noRaw}
      </div>
      <dl>
        {rows
          .filter(([, value]) => value)
          .map(([label, value]) => (
            <div key={label}>
              <dt>{label}</dt>
              <dd className={label === t.inspector.folder ? "" : "mono"} title={value ?? undefined}>
                {value}
              </dd>
            </div>
          ))}
      </dl>
      <section className="quality" aria-label={t.quality.title}>
        <header>
          <span>{t.quality.title}</span>
        </header>
        {score ? (
          <>
            <p className={`quality-verdict mono is-${score.verdict}`}>
              {t.quality.verdict[score.verdict]}
              <span className="faint">
                {"  "}
                {t.quality.sharpness} {Math.round(score.sharpness).toLocaleString()} · {t.quality.whole}{" "}
                {Math.round(score.whole).toLocaleString()}
              </span>
            </p>
            {best && (
              <p className="faint">{best.id === photo.id ? t.quality.sharpest : t.quality.ofBest(share ?? 0)}</p>
            )}
            {score.reasons.length > 0 && (
              <ul className="quality-reasons">
                {score.reasons.map((reason) => (
                  <li key={reason}>{t.quality.reasons[reason]}</li>
                ))}
              </ul>
            )}
            <p className="faint">{t.quality.hint}</p>
          </>
        ) : (
          <p className="faint">{t.quality.pending}</p>
        )}
      </section>
      <section className="flips" aria-label={t.flips.title}>
        <header>
          <span>{t.flips.title}</span>
          {flips && (
            <button className="text-button" onClick={onResetFlips}>
              {t.flips.reset}
            </button>
          )}
        </header>
        {flips && flips.shown > 0 ? (
          <>
            <p className={flips.p95 <= TARGET_MS ? "flips-figure mono is-met" : "flips-figure mono is-missed"}>
              {t.flips.p95(flips.p95)}
            </p>
            <p className="mono faint">{t.flips.spread(flips.median, flips.slowest)}</p>
            <p className="faint">{t.flips.share(flips.shown, flips.withinTarget, TARGET_MS)}</p>
          </>
        ) : (
          <p className="faint">{t.flips.none}</p>
        )}
        {flips && flips.standins + flips.overtaken > 0 && (
          <p className="faint">{t.flips.asides(flips.standins, flips.overtaken)}</p>
        )}
      </section>
    </aside>
  );
}
