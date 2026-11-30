import { useCallback, useEffect, useRef, useState } from "react";
import { api, inDesktopApp, type Card, type CopyPlan } from "../api";
import { formatBytes } from "../lib/format";
import { shootDate, storedPhotoRoot, storePhotoRoot } from "../lib/ingest";
import { t } from "../strings";

interface CardImportProps {
  card: Card;
  onStart: (card: Card, dest: string) => Promise<void>;
  onClose: () => void;
}

/** How long typing in the name waits before the destination is counted again. */
const PLAN_DELAY_MS = 250;

/**
 * Offered when a card is plugged in: what is on the card, where it would go,
 * and what is already there. Nothing is written before "start".
 */
export function CardImport({ card, onStart, onClose }: CardImportProps) {
  const [photoRoot, setPhotoRoot] = useState<string | null>(() => storedPhotoRoot());
  const [date, setDate] = useState(() => shootDate(card.firstCaptured, new Date()));
  const [name, setName] = useState("");
  const [plan, setPlan] = useState<CopyPlan | null>(null);
  const [planError, setPlanError] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);

  useEffect(() => {
    if (!photoRoot) return;
    let cancelled = false;
    setPlan(null);
    setPlanError(null);
    const timer = window.setTimeout(() => {
      api
        .planCardImport(card.root, photoRoot, date, name)
        .then((value) => !cancelled && setPlan(value))
        .catch((reason) => !cancelled && setPlanError(String(reason)));
    }, PLAN_DELAY_MS);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [card.root, photoRoot, date, name]);

  const chooseRoot = useCallback(async () => {
    if (!inDesktopApp) return;
    const { open } = await import("@tauri-apps/plugin-dialog");
    const selected = await open({ directory: true, multiple: false, defaultPath: photoRoot ?? undefined });
    if (typeof selected === "string") {
      setPhotoRoot(selected);
      storePhotoRoot(selected);
    }
  }, [photoRoot]);

  const start = useCallback(async () => {
    if (!plan || starting) return;
    setStarting(true);
    try {
      await onStart(card, plan.dest);
    } finally {
      setStarting(false);
    }
  }, [plan, starting, onStart, card]);

  const keys = useRef({ start, onClose });
  keys.current = { start, onClose };
  useEffect(() => {
    const listener = (event: KeyboardEvent) => {
      if (event.key === "Escape") keys.current.onClose();
      else if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) void keys.current.start();
      else return;
      event.preventDefault();
    };
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, []);

  return (
    <div className="finish-veil" role="presentation" onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
      <section className="finish card-import" role="dialog" aria-modal="true" aria-label={t.card.title}>
        <header>
          <h2>
            {t.card.title}
            <span className="card-label mono">{card.label}</span>
          </h2>
          <button className="icon-button" onClick={onClose} aria-label={t.dismiss}>
            ×
          </button>
        </header>

        <div className="finish-body">
          <p className="finish-line">{t.card.summary(card.photos, formatBytes(card.bytes))}</p>
          {card.rawOnly > 0 && <p>{t.card.rawOnly(card.rawOnly)}</p>}
          {card.otherFiles > 0 && <p className="faint">{t.card.others(card.otherFiles)}</p>}

          <div className="card-fields">
            <label className="card-field card-root">
              <span>{t.card.photoRoot}</span>
              <span className="mono card-path">{photoRoot ?? "—"}</span>
              <button className="ghost-button" onClick={() => void chooseRoot()}>
                {t.card.chooseRoot}
              </button>
            </label>
            <label className="card-field">
              <span>{t.card.date}</span>
              <input
                className="mono"
                type="date"
                value={date}
                onChange={(event) => event.target.value && setDate(event.target.value)}
              />
            </label>
            <label className="card-field">
              <span>{t.card.name}</span>
              <input
                type="text"
                value={name}
                placeholder={t.card.namePlaceholder}
                autoFocus
                onChange={(event) => setName(event.target.value)}
              />
            </label>
          </div>

          {!photoRoot ? (
            <p className="finish-warning">{t.card.noRoot}</p>
          ) : planError ? (
            <p className="finish-warning">{planError}</p>
          ) : !plan ? (
            <p className="faint">{t.card.planning}</p>
          ) : (
            <div className="card-dest">
              <strong>{t.card.dest}</strong>
              <p className="mono card-path">{plan.dest}</p>
              {plan.alreadyThere > 0 && <p>{t.card.alreadyThere(plan.alreadyThere)}</p>}
              {plan.conflicts.length > 0 && <p className="finish-warning">{t.card.conflicts(plan.conflicts.length)}</p>}
              {plan.keepsFolders && <p>{t.card.keepsFolders}</p>}
            </div>
          )}
          <p className="faint">{t.card.promise}</p>
        </div>

        <footer>
          <button className="ghost-button" onClick={onClose}>
            {t.card.cancel}
          </button>
          <button className="pencil-button" onClick={() => void start()} disabled={!plan || starting}>
            {t.card.start}
            <kbd>Ctrl</kbd>
            <kbd>Enter</kbd>
          </button>
        </footer>
      </section>
    </div>
  );
}
