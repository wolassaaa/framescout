import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, type ExportPlan, type ExportReport } from "../api";
import { EXPORT_SCOPES, firstScope, storedFolder, storedWithRaw, storeExportChoice, type ExportScope } from "../lib/export";
import { formatBytes } from "../lib/format";
import { t } from "../strings";

interface ExportProps {
  /** The photos each scope would export. */
  scopes: Record<ExportScope, string[]>;
  /** Resolves once every mark made so far is stored. */
  settled: () => Promise<unknown>;
  onClose: () => void;
}

type Stage =
  | { kind: "plan" }
  | { kind: "running"; done: number; total: number; stopping: boolean }
  | { kind: "done"; report: ExportReport }
  | { kind: "failed"; message: string };

/** How many files that were not copied are listed before "and N more". */
const LISTED = 6;

/** Words for the refusals the app has words for; otherwise the message itself. */
function failureText(reason: unknown): string {
  const message = String(reason);
  const known = Object.keys(t.export.refused).find((code) => message.includes(code));
  return known ? t.export.refused[known] : message;
}

/**
 * Copies of chosen photos in a folder the person names: which photos, with
 * or without their RAWs, then the folder, the copy and its result. The
 * photos themselves are only read; nothing is written before the folder is chosen.
 */
export function Export({ scopes: offered, settled, onClose }: ExportProps) {
  // As they were when the dialog opened: nothing behind it can change the marks.
  const [scopes] = useState(offered);
  const [scope, setScope] = useState<ExportScope>(() => firstScope(scopes));
  const [withRaw, setWithRaw] = useState(() => storedWithRaw());
  const [plan, setPlan] = useState<ExportPlan | null>(null);
  const [stage, setStage] = useState<Stage>({ kind: "plan" });
  const ids = scopes[scope];

  // What the chosen photos come to; counted again when the scope changes.
  useEffect(() => {
    let stale = false;
    setPlan(null);
    if (!ids.length) return;
    api.exportPlan(ids).then(
      (found) => !stale && setPlan(found),
      (reason) => !stale && setStage({ kind: "failed", message: failureText(reason) })
    );
    return () => {
      stale = true;
    };
  }, [ids]);

  useEffect(() => {
    const stop = api.onExportProgress((event) =>
      setStage((current) => (current.kind === "running" ? { ...current, done: event.photosDone, total: event.photos } : current))
    );
    return () => void stop.then((unlisten) => unlisten());
  }, []);

  const ready = stage.kind === "plan" && plan !== null && plan.photos > 0;

  const run = useCallback(async () => {
    if (!ready) return;
    let folder: string | null = null;
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const chosen = await open({ directory: true, multiple: false, defaultPath: storedFolder() ?? undefined });
      folder = typeof chosen === "string" ? chosen : null;
    } catch (reason) {
      setStage({ kind: "failed", message: failureText(reason) });
      return;
    }
    if (!folder) return;
    storeExportChoice({ folder, withRaw });
    setStage({ kind: "running", done: 0, total: ids.length, stopping: false });
    try {
      await settled();
      setStage({ kind: "done", report: await api.exportPhotos(ids, folder, withRaw) });
    } catch (reason) {
      setStage({ kind: "failed", message: failureText(reason) });
    }
  }, [ready, ids, withRaw, settled]);

  const stop = useCallback(() => {
    setStage((current) => (current.kind === "running" ? { ...current, stopping: true } : current));
    void api.cancelExport();
  }, []);

  // Esc leaves (never mid-copy); Ctrl+Enter goes on to the folder.
  const busy = stage.kind === "running";
  const keys = useRef({ run, onClose, busy });
  keys.current = { run, onClose, busy };
  useEffect(() => {
    const listener = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !keys.current.busy) keys.current.onClose();
      else if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) void keys.current.run();
      else return;
      event.preventDefault();
    };
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, []);

  const planLine = useMemo(() => {
    if (!plan) return null;
    const raw = !withRaw ? "" : plan.raws > 0 ? t.export.planRaw(plan.raws, formatBytes(plan.rawBytes)) : t.export.planNoRaw;
    return t.export.plan(plan.photos, formatBytes(plan.jpegBytes)) + raw;
  }, [plan, withRaw]);

  const report = stage.kind === "done" ? stage.report : null;

  return (
    <div className="finish-veil" role="presentation" onMouseDown={(event) => event.target === event.currentTarget && !busy && onClose()}>
      <section className="finish" role="dialog" aria-modal="true" aria-label={t.export.title}>
        <header>
          <h2>{report ? (report.stopped ? t.export.stoppedTitle : t.export.doneTitle) : t.export.title}</h2>
          <button className="icon-button" onClick={onClose} disabled={busy} aria-label={t.dismiss}>
            ×
          </button>
        </header>

        {stage.kind === "plan" && (
          <div className="finish-body">
            <p>{t.export.intro}</p>
            <div className="export-scopes" role="radiogroup" aria-label={t.export.scope}>
              {EXPORT_SCOPES.map((option) => (
                <label key={option} className={scopes[option].length ? "" : "is-off"}>
                  <input
                    type="radio"
                    name="export-scope"
                    checked={scope === option}
                    disabled={!scopes[option].length}
                    onChange={() => setScope(option)}
                  />
                  <span>{t.export.scopes[option]}</span>
                  <span className="mono faint">{t.export.count(scopes[option].length)}</span>
                </label>
              ))}
            </div>
            <label className="export-raw">
              <input
                type="checkbox"
                checked={withRaw}
                onChange={(event) => {
                  setWithRaw(event.target.checked);
                  storeExportChoice({ withRaw: event.target.checked });
                }}
              />
              {t.export.withRaw}
            </label>
            <p className="finish-line" role="status">
              {!ids.length ? t.export.nothing : (planLine ?? t.export.counting)}
            </p>
            {plan && plan.missing > 0 && <p className="finish-warning">{t.export.missing(plan.missing)}</p>}
          </div>
        )}

        {stage.kind === "running" && (
          <p className="finish-wait" role="status">
            {stage.stopping ? t.export.stopping : t.export.running}
            <span className="mono"> {t.export.progress(stage.done, stage.total)}</span>
          </p>
        )}

        {stage.kind === "failed" && (
          <div className="finish-body">
            <p className="finish-alarm">{t.export.failed}</p>
            <p className="finish-detail">{stage.message}</p>
          </div>
        )}

        {report && (
          <div className="finish-body finish-result">
            <p className="finish-line">{t.export.done(report.photos, report.copiedFiles, formatBytes(report.bytes))}</p>
            {report.alreadyThere > 0 && <p>{t.export.alreadyThere(report.alreadyThere)}</p>}
            {report.renamed > 0 && <p>{t.export.renamed(report.renamed)}</p>}
            {report.stopped && <p className="finish-warning">{t.export.stopped}</p>}
            <p className="mono">{t.export.dest(report.dest)}</p>
            {report.failed.length > 0 && (
              <div className="finish-trouble">
                <p>{t.export.failedFiles(report.failed.length)}</p>
                <ul className="finish-problems">
                  {report.failed.slice(0, LISTED).map((problem) => (
                    <li key={problem.file}>
                      <span className="mono">{problem.file}</span>
                      <span>{t.export.reasons[problem.reason] ?? problem.reason}</span>
                    </li>
                  ))}
                  {report.failed.length > LISTED && <li className="faint">{t.export.more(report.failed.length - LISTED)}</li>}
                </ul>
              </div>
            )}
          </div>
        )}

        <footer>
          {stage.kind === "plan" && (
            <>
              <button className="ghost-button" onClick={onClose}>
                {t.export.cancel}
              </button>
              <button className="pencil-button" onClick={() => void run()} disabled={!ready}>
                {t.export.choose}
                <kbd>Ctrl</kbd>
                <kbd>Enter</kbd>
              </button>
            </>
          )}
          {stage.kind === "running" && (
            <button className="ghost-button" onClick={stop} disabled={stage.stopping}>
              {t.export.stop}
            </button>
          )}
          {(stage.kind === "done" || stage.kind === "failed") && (
            <button className="pencil-button" onClick={onClose}>
              {t.export.close}
            </button>
          )}
        </footer>
      </section>
    </div>
  );
}
