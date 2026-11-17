import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { api, fileUrl, inDesktopApp, type CacheProgress, type OpenedShoot, type Shoot } from "./api";
import { Grid } from "./components/Grid";
import { Inspector } from "./components/Inspector";
import { Loupe } from "./components/Loupe";
import { Sidebar } from "./components/Sidebar";
import { moveCursor, type NavKey, type View } from "./lib/navigation";
import { t } from "./strings";

const NAV_KEYS = new Set<string>(["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"]);
const PREFETCH_AHEAD = 3;

export function App() {
  const [shoots, setShoots] = useState<Shoot[]>([]);
  const [current, setCurrent] = useState<OpenedShoot | null>(null);
  const [cursor, setCursor] = useState(0);
  const [view, setView] = useState<View>("grid");
  const [zoomed, setZoomed] = useState(false);
  const [cellSize, setCellSize] = useState(200);
  const [importing, setImporting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [progress, setProgress] = useState<CacheProgress | null>(null);
  const [readyThumbs, setReadyThumbs] = useState<Set<string>>(new Set());
  const [previews, setPreviews] = useState<Map<string, string>>(new Map());
  const gridShape = useRef({ columns: 1, pageRows: 1 });
  const pending = useRef<{ thumbs: string[]; previews: Array<[string, string]>; frame: number | null }>({
    thumbs: [],
    previews: [],
    frame: null
  });

  const photos = current?.photos ?? [];
  const photo = photos[cursor];

  const refreshShoots = useCallback(() => {
    api.listShoots().then(setShoots).catch((reason) => setError(String(reason)));
  }, []);

  const show = useCallback((opened: OpenedShoot) => {
    setCurrent(opened);
    setCursor(0);
    setZoomed(false);
    setProgress(null);
    setReadyThumbs(new Set(opened.photos.filter((item) => item.thumbReady).map((item) => item.id)));
    setPreviews(new Map());
    refreshShoots();
  }, [refreshShoots]);

  const importPath = useCallback(
    async (path: string) => {
      setImporting(true);
      setError(null);
      try {
        show(await api.importFolder(path));
        setView("grid");
      } catch (reason) {
        setError(String(reason));
      } finally {
        setImporting(false);
      }
    },
    [show]
  );

  const chooseFolder = useCallback(async () => {
    const selected = await openDialog({ directory: true, multiple: false });
    if (typeof selected === "string") await importPath(selected);
  }, [importPath]);

  const openShoot = useCallback(
    (shootId: string) => {
      setError(null);
      api.openShoot(shootId).then(show).catch((reason) => setError(String(reason)));
    },
    [show]
  );

  // Background cache events arrive one per photo; apply them once per frame.
  useEffect(() => {
    if (!inDesktopApp) return;
    refreshShoots();
    const flush = () => {
      const batch = pending.current;
      batch.frame = null;
      if (batch.thumbs.length) {
        const ids = batch.thumbs.splice(0);
        setReadyThumbs((previous) => {
          const next = new Set(previous);
          ids.forEach((id) => next.add(id));
          return next;
        });
      }
      if (batch.previews.length) {
        const entries = batch.previews.splice(0);
        setPreviews((previous) => new Map([...previous, ...entries]));
      }
    };
    const schedule = () => {
      if (pending.current.frame === null) pending.current.frame = requestAnimationFrame(flush);
    };
    const subscriptions = [
      api.onDerived((event) => {
        if (event.kind === "thumb") pending.current.thumbs.push(event.photoId);
        else pending.current.previews.push([event.photoId, event.path]);
        schedule();
      }),
      api.onCacheProgress(setProgress),
      getCurrentWebview().onDragDropEvent((event) => {
        if (event.payload.type === "drop" && event.payload.paths[0]) void importPath(event.payload.paths[0]);
      })
    ];
    return () => subscriptions.forEach((subscription) => void subscription.then((unlisten) => unlisten()));
  }, [refreshShoots, importPath]);

  // In the loupe, make sure the current preview exists and warm the next few.
  useEffect(() => {
    if (view !== "loupe" || !photo) return;
    let cancelled = false;
    const targets = [cursor, ...Array.from({ length: PREFETCH_AHEAD }, (_, step) => cursor + step + 1), cursor - 1]
      .map((index) => photos[index])
      .filter((item): item is NonNullable<typeof item> => Boolean(item));
    targets.forEach((target, order) => {
      if (previews.has(target.id)) return;
      api
        .ensurePreview(target.id)
        .then((path) => {
          if (cancelled) return;
          if (order > 0) new Image().src = fileUrl(path);
          setPreviews((previous) => (previous.has(target.id) ? previous : new Map(previous).set(target.id, path)));
        })
        .catch((reason) => order === 0 && setError(String(reason)));
    });
    return () => {
      cancelled = true;
    };
    // `previews` is read, not watched: re-running on every cache event would refetch.
  }, [view, cursor, photo?.id]);

  const onLayout = useCallback((columns: number, pageRows: number) => {
    gridShape.current = { columns, pageRows };
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.target instanceof HTMLInputElement || event.ctrlKey || event.metaKey || event.altKey) return;
      if (NAV_KEYS.has(event.key)) {
        event.preventDefault();
        const { columns, pageRows } = gridShape.current;
        setCursor((value) => moveCursor(value, event.key as NavKey, photos.length, view, columns, pageRows));
        return;
      }
      switch (event.key.toLowerCase()) {
        case "g":
          setView("grid");
          setZoomed(false);
          break;
        case "e":
        case "enter":
          if (photos.length) setView("loupe");
          break;
        case "escape":
          if (zoomed) setZoomed(false);
          else setView("grid");
          break;
        case "z":
          if (view === "loupe") setZoomed((value) => !value);
          else if (photos.length) {
            setView("loupe");
            setZoomed(true);
          }
          break;
        default:
          return;
      }
      event.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [photos.length, view, zoomed]);

  const isReady = useCallback((photoId: string) => readyThumbs.has(photoId), [readyThumbs]);

  const status = useMemo(() => {
    if (!progress || progress.shootId !== current?.shoot.id) return null;
    if (progress.done < progress.total) return { label: t.cacheProgress(progress.done, progress.total), value: progress.done / progress.total };
    return null;
  }, [progress, current?.shoot.id]);

  if (!inDesktopApp) {
    return (
      <div className="standalone">
        <p>{t.notInDesktop}</p>
      </div>
    );
  }

  return (
    <div className="app">
      <Sidebar
        shoots={shoots}
        currentId={current?.shoot.id ?? null}
        importing={importing}
        onImport={() => void chooseFolder()}
        onOpen={openShoot}
      />
      <main className="workspace">
        <header className="toolbar">
          <div className="toolbar-title">
            {current ? (
              <>
                <strong>{current.shoot.name}</strong>
                <span className="muted">
                  {t.photos(current.shoot.photoCount)}
                  {current.shoot.rawCount > 0 && ` · ${t.withRaw(current.shoot.rawCount)}`}
                </span>
                {current.shoot.rawOnly > 0 && <span className="warning">{t.rawOnlySkipped(current.shoot.rawOnly)}</span>}
              </>
            ) : null}
          </div>
          {current && photos.length > 0 && (
            <div className="toolbar-controls">
              {view === "grid" ? (
                <label className="size-control" title={t.thumbSize}>
                  <input
                    type="range"
                    min={120}
                    max={360}
                    step={20}
                    value={cellSize}
                    onChange={(event) => setCellSize(Number(event.target.value))}
                  />
                </label>
              ) : (
                <button className="ghost-button" onClick={() => setZoomed((value) => !value)}>
                  {zoomed ? t.zoomOff : t.zoomOn}
                </button>
              )}
              <div className="segmented">
                <button className={view === "grid" ? "active" : ""} onClick={() => setView("grid")}>
                  {t.grid}
                </button>
                <button className={view === "loupe" ? "active" : ""} onClick={() => setView("loupe")}>
                  {t.loupe}
                </button>
              </div>
            </div>
          )}
          {status && (
            <div className="progress" title={status.label}>
              <div className="progress-bar" style={{ width: `${Math.round(status.value * 100)}%` }} />
              <span>{status.label}</span>
            </div>
          )}
        </header>

        {error && (
          <div className="error-banner" role="alert">
            <strong>{t.error}</strong> {error}
            <button className="ghost-button" onClick={() => setError(null)}>
              ×
            </button>
          </div>
        )}

        <section className="stage">
          {!current ? (
            <div className="empty-state">
              <h1>{t.welcomeTitle}</h1>
              <p>{t.welcomeBody}</p>
              <button className="primary-button large" onClick={() => void chooseFolder()} disabled={importing}>
                {importing ? t.importing : t.importFolder}
              </button>
              <p className="muted small">{t.dropHint}</p>
            </div>
          ) : photos.length === 0 ? (
            <div className="empty-state">
              <h1>{t.emptyShootTitle}</h1>
              <p>{t.emptyShootBody}</p>
            </div>
          ) : view === "grid" ? (
            <Grid
              photos={photos}
              cursor={cursor}
              cellSize={cellSize}
              isReady={isReady}
              onSelect={setCursor}
              onOpen={(index) => {
                setCursor(index);
                setView("loupe");
              }}
              onLayout={onLayout}
            />
          ) : (
            <Loupe
              photos={photos}
              cursor={cursor}
              previewPath={photo ? previews.get(photo.id) : undefined}
              zoomed={zoomed}
              isReady={isReady}
              onSelect={setCursor}
              onToggleZoom={() => setZoomed((value) => !value)}
            />
          )}
        </section>
        <footer className="statusbar muted">{t.shortcuts}</footer>
      </main>
      <Inspector photo={photo} index={cursor} count={photos.length} />
    </div>
  );
}
