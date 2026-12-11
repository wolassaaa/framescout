import type { Photo } from "../api";
import { formatAperture, formatBytes, formatCaptured, formatFocal, formatShutter, rawExtension } from "../lib/format";
import { JUDGE_LINES, sharpLooks } from "../lib/rank";
import { shareOfBest, type BurstBest } from "../lib/sharpness";
import { TARGET_MS, type FlipSummary } from "../lib/timing";
import { t } from "../strings";

interface InspectorProps {
  photo: Photo | undefined;
  /** The sharpest frame of the photo's burst, if it is in one. */
  best: BurstBest | undefined;
  /** The detector that scores this shoot, if there is one. */
  subjectModel: string | null;
  /** Measured flip times in the loupe; null before the first flip. */
  flips: FlipSummary | null;
  onResetFlips: () => void;
  onClose: () => void;
}

/** A sheet that slides over the right edge; toggled with I. */
export function Inspector({ photo, best, subjectModel, flips, onResetFlips, onClose }: InspectorProps) {
  if (!photo) return null;
  const score = photo.score;
  const subject = photo.subject;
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
      <section className="quality" aria-label={t.subject.title}>
        <header>
          <span>{t.subject.title}</span>
        </header>
        {subject ? (
          <>
            <p className="quality-verdict mono">
              {t.subject.category[subject.category]}
              {"  "}
              {t.subject.score(subject.score)}
            </p>
            {subject.category === "scene" && typeof subject.racing === "number" ? (
              <p className="faint">{t.subject.notRacing}</p>
            ) : null}
            <ul className="subject-parts">
              {subject.parts.map((part) => (
                <li key={part.part}>
                  <span>{t.subject.parts[part.part]}</span>
                  <span className="subject-bar" aria-hidden>
                    <span style={{ width: `${Math.round(part.value * 100)}%` }} />
                  </span>
                  <span className="mono faint">{part.lost >= 0.5 ? `−${Math.round(part.lost)}` : ""}</span>
                </li>
              ))}
            </ul>
            {!subject.box && <p className="faint">{t.subject.noBox}</p>}
            <p className="faint">{t.subject.hint}</p>
          </>
        ) : (
          <p className="faint">{subjectModel ? t.subject.pending : t.subject.none}</p>
        )}
        {subjectModel && <p className="faint">{t.subject.model(subjectModel)}</p>}
      </section>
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
            <p className="faint">
              {typeof score.focus === "number"
                ? `${t.quality.focus} ${Math.round(score.focus).toLocaleString()}`
                : t.quality.noFocus}
            </p>
            {sharpLooks(photo).map((look) => {
              const shown = (value: number) =>
                look.lines === JUDGE_LINES ? String(Math.round(value * 100)) : value.toFixed(1);
              return (
                <p key={look.look} className={look.sharp === "sharp" ? "faint" : "quality-verdict is-review"}>
                  {t.quality.look(
                    t.quality.lookName[look.look],
                    shown(look.value),
                    (look.look === "judge" ? t.quality.judgeWord : t.quality.sharpWord)[look.sharp],
                    shown(look.lines.blurred),
                    shown(look.lines.soft)
                  )}
                </p>
              );
            })}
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
