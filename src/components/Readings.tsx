import type { Photo } from "../api";
import { sharpLooks, worstLook } from "../lib/rank";
import type { Suggestion } from "../lib/suggest";
import { t } from "../strings";
import { lookNumber } from "./BurstReview";
import { QualityBadge } from "./Grid";

/**
 * What the scorer read on a frame, on one line: its tag, its weighted mean
 * out of 100 and its place in the burst, how sharp the worst look says it
 * is, each look's number, and the detector's score. Shown under a frame in
 * compare and over the loupe; D hides it.
 */
export function Readings({ photo, picks }: { photo: Photo; picks: Map<string, Suggestion> }) {
  const suggestion = picks.get(photo.id);
  const worst = worstLook(photo);
  const subject = photo.subject;
  if (!suggestion && !worst && !subject) return <span className="readings mono faint">{t.readings.pending}</span>;
  return (
    <span className="readings mono">
      <QualityBadge photo={photo} picks={picks} />
      {typeof suggestion?.value === "number" && (
        <span className="readings-value">{t.readings.value(Math.round(suggestion.value * 100))}</span>
      )}
      {suggestion && suggestion.size > 1 && <span>{t.readings.rank(suggestion.rank + 1, suggestion.size)}</span>}
      {worst && <span className={`readings-sharp is-${worst.sharp}`}>{t.review.sharpBy[worst.look][worst.sharp]}</span>}
      {sharpLooks(photo).map((look) => (
        <span key={look.look} className="faint">
          {t.review.lookValue[look.look](lookNumber(look))}
        </span>
      ))}
      {subject && <span className="faint">{t.readings.subject(t.subject.category[subject.category], subject.score)}</span>}
    </span>
  );
}
