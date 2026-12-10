import type { CopyProgress, ImportDone } from "../api";
import { firstProblems } from "../lib/finish";
import { formatBytes } from "../lib/format";
import { copiedShare } from "../lib/ingest";
import { t } from "../strings";

/** A thin bar across the top while a card copies; it never covers the photos. */
export function CopyBar({ label, progress, onStop }: { label: string; progress: CopyProgress | null; onStop: () => void }) {
  const done = progress?.photosDone ?? 0;
  const total = progress?.photos ?? 0;
  return (
    <div className="copy-bar" role="status">
      <i style={{ transform: `scaleX(${copiedShare(progress)})` }} />
      <span className="mono">{t.card.copying(label, done, total)}</span>
      {progress && progress.failed > 0 && <span className="caution">{t.card.failedSoFar(progress.failed)}</span>}
      <button className="text-button" onClick={onStop}>
        {t.card.stop}
      </button>
    </div>
  );
}

/** What the copy did, until dismissed. */
export function CopyResult({ done, onDismiss }: { done: ImportDone; onDismiss: () => void }) {
  const report = done.report;
  const title = !report ? t.card.failedTitle : report.stopped ? t.card.stoppedTitle : t.card.doneTitle;
  const { shown, more } = firstProblems(report?.failed ?? []);
  return (
    <aside className={`copy-result${!report || report.failed.length ? " has-trouble" : ""}`} role="status">
      <header>
        <strong>{title}</strong>
        <button className="icon-button" onClick={onDismiss} aria-label={t.dismiss}>
          ×
        </button>
      </header>
      {done.error && <p>{done.error}</p>}
      {report && (
        <>
          <p>{t.card.copied(report.photos, report.copiedFiles + report.alreadyThere, formatBytes(report.bytes))}</p>
          {report.alreadyThere > 0 && <p className="faint">{t.card.skipped(report.alreadyThere)}</p>}
          {report.stopped && <p className="caution">{t.card.stopped[report.stopped] ?? report.stopped}</p>}
          {report.failed.length > 0 && (
            <>
              <p>{t.card.failed(report.failed.length)}</p>
              <ul className="finish-problems">
                {shown.map((problem, index) => (
                  <li key={`${problem.fileName}-${index}`}>
                    <span className="mono">{problem.fileName}</span>
                    <span>{t.card.reasons[problem.reason] ?? problem.reason}</span>
                  </li>
                ))}
                {more > 0 && <li className="faint">{t.finish.more(more)}</li>}
              </ul>
            </>
          )}
          <p className="faint">{t.card.cardUntouched}</p>
          <p className="faint mono copy-manifest" title={report.manifest}>
            {t.labelled(t.card.manifest, report.manifest)}
          </p>
        </>
      )}
    </aside>
  );
}
