import { useCallback, useEffect, useRef, useState } from "react";
import {
  api,
  type Destination,
  type FinishPlan,
  type FinishReport,
  type FinishSummary,
  type Held,
  type LabelNames,
  type Problem,
  type UndoReport
} from "../api";
import {
  binIsTheObstacle,
  canRecycle,
  canWriteSidecars,
  finishActions,
  finishHadProblems,
  firstProblems,
  storedDestination,
  storedLabelNames,
  storeDestination,
  storeLabelNames,
  undoHadProblems
} from "../lib/finish";
import { formatBytes } from "../lib/format";
import { t } from "../strings";

interface FinishProps {
  shootId: string;
  /** Resolves once every mark made so far is stored, so the plan counts them. */
  settled: () => Promise<unknown>;
  /** Photos left or came back: the shoot needs reloading. */
  onChanged: () => Promise<void>;
  onClose: () => void;
}

type Stage =
  | { kind: "loading" }
  | { kind: "plan"; plan: FinishPlan; last: FinishSummary | null }
  | { kind: "running"; undo: boolean; done: number; total: number }
  | { kind: "done"; report: FinishReport; destination: Destination }
  | { kind: "undone"; report: UndoReport; batchId: string }
  | { kind: "failed"; message: string };

/** Words for the refusals the app has words for; otherwise the message itself. */
function failureText(reason: unknown): string {
  const message = String(reason);
  if (message.includes("plan-changed")) return t.finish.planChanged;
  if (message.includes("shoot-busy")) return t.finish.busy;
  return message;
}

/**
 * The last step of a shoot: a count of what would happen, a confirmation,
 * the result, and a way back. Nothing is moved or written before "confirm".
 */
export function Finish({ shootId, settled, onChanged, onClose }: FinishProps) {
  const [stage, setStage] = useState<Stage>({ kind: "loading" });
  const [wantRecycle, setWantRecycle] = useState(true);
  const [wantSidecars, setWantSidecars] = useState(true);
  const [labelNames, setLabelNames] = useState<LabelNames>(() => storedLabelNames());
  const [destination, setDestination] = useState<Destination>(() => storedDestination());
  /** The holding folder of the shoot's drive: `undefined` while it is counted. */
  const [held, setHeld] = useState<Held | null | undefined>(undefined);

  const load = useCallback(
    async (to: Destination) => {
      setStage({ kind: "loading" });
      try {
        await settled();
        const [plan, last] = await Promise.all([api.finishPlan(shootId, to), api.lastFinish(shootId)]);
        setStage({ kind: "plan", plan, last });
      } catch (reason) {
        setStage({ kind: "failed", message: String(reason) });
      }
    },
    [shootId, settled]
  );

  /** Counts the holding folder again; a large one takes a moment, so it never holds the page up. */
  const countHeld = useCallback(() => {
    setHeld(undefined);
    api.holdingFolder(shootId).then(setHeld, () => setHeld(null));
  }, [shootId]);

  useEffect(() => {
    void load(destination);
    countHeld();
    // Counted once, when the page opens.
  }, []);

  // The run reports how many photos have moved.
  useEffect(() => {
    const stop = api.onFinishProgress((event) => {
      if (event.shootId !== shootId) return;
      setStage((current) =>
        current.kind === "running" && !current.undo ? { ...current, done: event.done, total: event.total } : current
      );
    });
    return () => void stop.then((unlisten) => unlisten());
  }, [shootId]);

  /** The two places have different limits, so the plan is counted again. */
  const chooseDestination = (to: Destination) => {
    if (to === destination) return;
    setDestination(to);
    storeDestination(to);
    void load(to);
  };

  const actions = stage.kind === "plan" ? finishActions(stage.plan, wantRecycle, wantSidecars) : null;
  const token = stage.kind === "plan" ? stage.plan.token : "";

  const confirm = useCallback(async () => {
    if (!actions?.any) return;
    setStage({ kind: "running", undo: false, done: 0, total: 0 });
    try {
      const report = await api.finish(
        shootId,
        { recycle: actions.recycle, writeSidecars: actions.writeSidecars, labelNames, destination },
        token
      );
      await onChanged();
      setStage({ kind: "done", report, destination });
    } catch (reason) {
      setStage({ kind: "failed", message: failureText(reason) });
    }
    countHeld();
  }, [actions, token, shootId, labelNames, destination, onChanged, countHeld]);

  const undo = useCallback(
    async (batchId: string) => {
      setStage({ kind: "running", undo: true, done: 0, total: 0 });
      try {
        const report = await api.undoFinish(batchId);
        await onChanged();
        setStage({ kind: "undone", report, batchId });
      } catch (reason) {
        setStage({ kind: "failed", message: failureText(reason) });
      }
      countHeld();
    },
    [onChanged, countHeld]
  );

  const chooseLabels = (names: LabelNames) => {
    setLabelNames(names);
    storeLabelNames(names);
  };

  // Esc leaves (never mid-run); Ctrl+Enter confirms. A bare Enter does nothing,
  // so a stray key press cannot start the run.
  const keys = useRef({ confirm, onClose, busy: false });
  keys.current = { confirm, onClose, busy: stage.kind === "running" };
  useEffect(() => {
    const listener = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !keys.current.busy) keys.current.onClose();
      else if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) void keys.current.confirm();
      else return;
      event.preventDefault();
    };
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, []);

  const busy = stage.kind === "running";

  return (
    <div className="finish-veil" role="presentation" onMouseDown={(event) => event.target === event.currentTarget && !busy && onClose()}>
      <section className="finish" role="dialog" aria-modal="true" aria-label={t.finish.title}>
        <header>
          <h2>{stage.kind === "done" ? t.finish.doneTitle : stage.kind === "undone" ? t.finish.undoneTitle : t.finish.title}</h2>
          <button className="icon-button" onClick={onClose} disabled={busy} aria-label={t.dismiss}>
            ×
          </button>
        </header>

        {stage.kind === "loading" && <p className="finish-wait">{t.finish.loading}</p>}
        {stage.kind === "running" && (
          <p className="finish-wait" role="status">
            {stage.undo ? t.finish.undoing : t.finish.running}
            {stage.total > 0 && <span className="mono"> {t.finish.progress(stage.done, stage.total)}</span>}
          </p>
        )}

        {stage.kind === "failed" && (
          <div className="finish-body">
            <p className="finish-alarm">{t.finish.failed}</p>
            <p className="finish-detail">{stage.message}</p>
          </div>
        )}

        {stage.kind === "plan" && (
          <div className="finish-body">
            <dl className="finish-tally">
              <div className="is-kept">
                <dt>{t.finish.kept}</dt>
                <dd>{stage.plan.kept.toLocaleString()}</dd>
              </div>
              <div className="is-rejected">
                <dt>{t.finish.rejected}</dt>
                <dd>
                  {stage.plan.rejected.toLocaleString()}
                  {stage.plan.recycleBytes > 0 && <small className="mono">{t.finish.size(formatBytes(stage.plan.recycleBytes))}</small>}
                </dd>
              </div>
              <div>
                <dt>{t.finish.unflagged}</dt>
                <dd>{stage.plan.unflagged.toLocaleString()}</dd>
              </div>
            </dl>

            <div className={`finish-step${actions?.recycle ? "" : " is-off"}`}>
              <label className="toggle">
                <input
                  type="checkbox"
                  checked={Boolean(actions?.recycle)}
                  disabled={!canRecycle(stage.plan)}
                  onChange={(event) => setWantRecycle(event.target.checked)}
                />
              </label>
              <strong>{t.finish.recycle(stage.plan.rejected - stage.plan.missing, destination)}</strong>
              {stage.plan.recycleFiles === 0 ? (
                <p>{t.finish.recycleNone}</p>
              ) : stage.plan.recycleRefused ? (
                <p className="finish-warning">
                  {t.finish.refused[stage.plan.recycleRefused]}
                  {destination === "recycle-bin" && binIsTheObstacle(stage.plan) && ` ${t.finish.useHolding}`}
                </p>
              ) : (
                <p>{t.finish.recycleDetail(stage.plan.recycleFiles, destination)}</p>
              )}
              {stage.plan.recycleFiles > 0 && (
                <div className="finish-choice" role="radiogroup" aria-label={t.finish.destination}>
                  <span>{t.finish.destination}</span>
                  {(["holding", "recycle-bin"] as const).map((to) => (
                    <label key={to}>
                      <input type="radio" name="destination" checked={destination === to} onChange={() => chooseDestination(to)} />
                      {to === "holding" ? t.finish.toHolding : t.finish.toBin}
                    </label>
                  ))}
                  <span className="faint">{t.finish.destinationHint}</span>
                </div>
              )}
              {stage.plan.missing > 0 && <p>{t.finish.missing(stage.plan.missing)}</p>}
            </div>

            <div className={`finish-step${actions?.writeSidecars ? "" : " is-off"}`}>
              <label className="toggle">
                <input
                  type="checkbox"
                  checked={Boolean(actions?.writeSidecars)}
                  disabled={!canWriteSidecars(stage.plan)}
                  onChange={(event) => setWantSidecars(event.target.checked)}
                />
              </label>
              <strong>{t.finish.sidecars(stage.plan.sidecars)}</strong>
              {stage.plan.sidecars === 0 ? (
                <p>{t.finish.sidecarsNone}</p>
              ) : stage.plan.writeRefused ? (
                <p className="finish-warning">{t.finish.refused[stage.plan.writeRefused]}</p>
              ) : (
                <>
                  <p>
                    {stage.plan.sidecarsExisting > 0 ? t.finish.sidecarsMerge(stage.plan.sidecarsExisting) : t.finish.sidecarsNew}
                  </p>
                  <div className="finish-choice" role="radiogroup" aria-label={t.finish.labelNames}>
                    <span>{t.finish.labelNames}</span>
                    {(["chinese", "english"] as const).map((names) => (
                      <label key={names}>
                        <input type="radio" name="label-names" checked={labelNames === names} onChange={() => chooseLabels(names)} />
                        {names === "chinese" ? t.finish.labelChinese : t.finish.labelEnglish}
                      </label>
                    ))}
                    <span className="faint">{t.finish.labelHint}</span>
                  </div>
                </>
              )}
              {stage.plan.jpegOnly > 0 && <p>{t.finish.jpegOnly(stage.plan.jpegOnly)}</p>}
            </div>

            <HeldLine held={held} shootId={shootId} />

            {stage.last && (
              <div className="finish-last">
                <span>{t.finish.last(stage.last.recycledPhotos, stage.last.sidecars, stage.last.destination)}</span>
                <button className="text-button" onClick={() => void undo(stage.last!.batchId)}>
                  {t.finish.undoLast}
                </button>
              </div>
            )}
          </div>
        )}

        {stage.kind === "done" && (
          <div className="finish-body finish-result">
            {stage.report.lost.length > 0 && (
              <div className="finish-alarm">
                <p>{t.finish.lost(stage.report.lost.length)}</p>
                <ul className="finish-problems">
                  {stage.report.lost.map((path) => (
                    <li key={path} className="mono">
                      {path}
                    </li>
                  ))}
                </ul>
              </div>
            )}
            {stage.report.recycledPhotos > 0 && (
              <p className="finish-line">
                {t.finish.recycled(
                  stage.report.recycledPhotos,
                  stage.report.recycledFiles,
                  formatBytes(stage.report.recycledBytes),
                  stage.destination
                )}
              </p>
            )}
            {stage.destination === "holding" && <HeldLine held={held} shootId={shootId} />}
            {stage.report.sidecarsCreated + stage.report.sidecarsMerged > 0 && (
              <p className="finish-line">{t.finish.written(stage.report.sidecarsCreated, stage.report.sidecarsMerged)}</p>
            )}
            {stage.report.batchId === null && !finishHadProblems(stage.report) && <p className="finish-line">{t.finish.nothingDone}</p>}
            {stage.report.sidecarsUnchanged > 0 && <p>{t.finish.unchanged(stage.report.sidecarsUnchanged)}</p>}
            {stage.report.jpegOnly > 0 && <p>{t.finish.jpegOnly(stage.report.jpegOnly)}</p>}
            {stage.report.recycleRefused && <p className="finish-warning">{t.finish.refused[stage.report.recycleRefused]}</p>}
            {stage.report.writeRefused && stage.report.writeRefused !== stage.report.recycleRefused && (
              <p className="finish-warning">{t.finish.refused[stage.report.writeRefused]}</p>
            )}
            <Problems title={t.finish.failedPhotos(stage.report.recycleFailed.length)} problems={stage.report.recycleFailed} />
            {stage.report.recycleSkipped > 0 && <p>{t.finish.skipped(stage.report.recycleSkipped)}</p>}
            <Problems title={t.finish.failedSidecars(stage.report.sidecarFailed.length)} problems={stage.report.sidecarFailed} />
          </div>
        )}

        {stage.kind === "undone" && (
          <div className="finish-body finish-result">
            {stage.report.restoredFiles > 0 && (
              <p className="finish-line">{t.finish.restored(stage.report.restoredPhotos, stage.report.restoredFiles)}</p>
            )}
            {stage.report.sidecarsReverted > 0 && <p className="finish-line">{t.finish.reverted(stage.report.sidecarsReverted)}</p>}
            <Problems title={t.finish.notRestored(stage.report.notRestored.length)} problems={stage.report.notRestored} />
            <Problems title={t.finish.sidecarsKept(stage.report.sidecarsKept.length)} problems={stage.report.sidecarsKept} />
            {!stage.report.complete && undoHadProblems(stage.report) && <p>{t.finish.undoIncomplete}</p>}
          </div>
        )}

        <footer>
          {stage.kind === "plan" && (
            <>
              {!actions?.any && <span className="faint">{t.finish.nothing}</span>}
              <button className="ghost-button" onClick={onClose}>
                {t.finish.cancel}
              </button>
              <button className="pencil-button" onClick={() => void confirm()} disabled={!actions?.any}>
                {t.finish.confirm}
                <kbd>Ctrl</kbd>
                <kbd>Enter</kbd>
              </button>
            </>
          )}
          {stage.kind === "done" && (
            <>
              {stage.report.batchId && (
                <button className="ghost-button" onClick={() => void undo(stage.report.batchId!)}>
                  {t.finish.undo}
                </button>
              )}
              <button className="pencil-button" onClick={onClose}>
                {t.finish.close}
              </button>
            </>
          )}
          {stage.kind === "undone" && (
            <>
              {!stage.report.complete && (
                <button className="ghost-button" onClick={() => void undo(stage.batchId)}>
                  {t.finish.retryUndo}
                </button>
              )}
              <button className="pencil-button" onClick={onClose}>
                {t.finish.close}
              </button>
            </>
          )}
          {stage.kind === "failed" && (
            <button className="ghost-button" onClick={onClose}>
              {t.dismiss}
            </button>
          )}
        </footer>
      </section>
    </div>
  );
}

/** What the drive's holding folder holds now, and a way to look into it. Nothing on a drive without one. */
function HeldLine({ held, shootId }: { held: Held | null | undefined; shootId: string }) {
  if (held === null) return null;
  if (held === undefined) return <p className="finish-held faint">{t.finish.heldCounting}</p>;
  return (
    <div className="finish-held">
      <span>{t.finish.held(held.path, held.files, formatBytes(held.bytes))}</span>
      {held.exists && (
        <button className="text-button" onClick={() => void api.openHoldingFolder(shootId).catch(() => {})}>
          {t.finish.openHeld}
        </button>
      )}
    </div>
  );
}

/** A short list of files that were left alone, each with its reason. */
function Problems({ title, problems }: { title: string; problems: Problem[] }) {
  if (!problems.length) return null;
  const { shown, more } = firstProblems(problems);
  return (
    <div className="finish-trouble">
      <p>{title}</p>
      <ul className="finish-problems">
        {shown.map((problem, index) => (
          <li key={`${problem.fileName}-${index}`}>
            <span className="mono">{problem.fileName}</span>
            <span>{t.finish.reasons[problem.reason] ?? problem.reason}</span>
          </li>
        ))}
        {more > 0 && <li className="faint">{t.finish.more(more)}</li>}
      </ul>
    </div>
  );
}
