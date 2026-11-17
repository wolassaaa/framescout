import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, fileUrl, inDemo, inDesktopApp, type CacheProgress, type OpenedShoot, type Shoot } from "./api";
import { Grid } from "./components/Grid";
import { Inspector } from "./components/Inspector";
import { Library } from "./components/Library";
import { Loupe } from "./components/Loupe";
import { formatSpan } from "./lib/format";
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
  const [showInfo, setShowInfo] = useState(false);
  const [showKeys, setShowKeys] = useState(true);
  const [cellSize, setCellSize] = useState(240);
  const [importing, setImporting] = useState(false);
  const [dragging, setDragging] = useState(false);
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

  const show = useCallback(
    (opened: OpenedShoot) => {
      setCurrent(opened);
      setCursor(0);
      setView("grid");
      setZoomed(false);
      setProgress(null);
      setReadyThumbs(new Set(opened.photos.filter((item) => item.thumbReady).map((item) => item.id)));
      setPreviews(new Map());
      refreshShoots();
    },
    [refreshShoots]
  );

  const importPath = useCallback(
    async (path: string) => {
      setImporting(true);
      setError(null);
      try {
        show(await api.importFolder(path));
      } catch (reason) {
        setError(String(reason));
      } finally {
        setImporting(false);
      }
    },
    [show]
  );

  const chooseFolder = useCallback(async () => {
    if (!inDesktopApp) return;
    const { open } = await import("@tauri-apps/plugin-dialog");
    const selected = await open({ directory: true, multiple: false });
    if (typeof selected === "string") await importPath(selected);
  }, [importPath]);

  const openShoot = useCallback(
    (shootId: string) => {
      setError(null);
      api.openShoot(shootId).then(show).catch((reason) => setError(String(reason)));
    },
    [show]
  );

  const backToLibrary = useCallback(() => {
    setCurrent(null);
    setShowInfo(false);
    refreshShoots();
  }, [refreshShoots]);

  // Background cache events arrive one per photo; apply them once per frame.
  useEffect(() => {
    if (!inDesktopApp && !inDemo) return;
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
      api.onCacheProgress(setProgress)
    ];
    if (inDesktopApp) {
      subscriptions.push(
        import("@tauri-apps/api/webview").then(({ getCurrentWebview }) =>
          getCurrentWebview().onDragDropEvent((event) => {
            const type = event.payload.type;
            setDragging(type === "enter" || type === "over");
            if (event.payload.type === "drop" && event.payload.paths[0]) void importPath(event.payload.paths[0]);
          })
        )
      );
    }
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
      if (!current) {
        if (event.key.toLowerCase() === "o") void chooseFolder();
        return;
      }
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
        case "z":
          if (!photos.length) break;
          if (view === "grid") {
            setView("loupe");
            setZoomed(true);
          } else setZoomed((value) => !value);
          break;
        case "i":
          setShowInfo((value) => !value);
          break;
        case "?":
        case "/":
          setShowKeys((value) => !value);
          break;
        case "escape":
          if (zoomed) setZoomed(false);
          else if (view === "loupe") setView("grid");
          else if (showInfo) setShowInfo(false);
          else backToLibrary();
          break;
        default:
          return;
      }
      event.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [current, photos.length, view, zoomed, showInfo, backToLibrary, chooseFolder]);

  const isReady = useCallback((photoId: string) => readyThumbs.has(photoId), [readyThumbs]);

  const status = useMemo(() => {
    if (!progress || progress.shootId !== current?.shoot.id || progress.done >= progress.total) return null;
    return { label: t.cacheProgress(progress.done, progress.total), value: progress.done / Math.max(1, progress.total) };
  }, [progress, current?.shoot.id]);

  if (!inDesktopApp && !inDemo) {
    return (
      <div className="standalone">
        <p>{t.notInDesktop}</p>
      </div>
    );
  }

  return (
    <div className="app">
      {error && (
        <div className="toast" role="alert">
          <strong>{t.error}</strong>
          <span>{error}</span>
          <button className="icon-button" onClick={() => setError(null)} aria-label={t.dismiss}>
            ×
          </button>
        </div>
      )}

      {dragging && (
        <div className="drop-veil">
          <span>{t.dropNow}</span>
        </div>
      )}

      {!current ? (
        <Library shoots={shoots} importing={importing} onImport={() => void chooseFolder()} onOpen={openShoot} />
      ) : (
        <div className={`workspace view-${view}`}>
          <header className="topbar">
            <button className="back-link" onClick={backToLibrary}>
              <span aria-hidden>←</span> {t.library}
            </button>
            <div className="topbar-title">
              <h1>{current.shoot.name}</h1>
              <span className="mono faint">
                {[formatSpan(current.shoot.firstCaptured, current.shoot.lastCaptured), t.photos(current.shoot.photoCount)]
                  .filter(Boolean)
                  .join("  ·  ")}
              </span>
              {current.shoot.rawOnly > 0 && <span className="caution">{t.rawOnlySkipped(current.shoot.rawOnly)}</span>}
            </div>
            <div className="topbar-tools">
              {view === "grid" && (
                <input
                  className="density"
                  type="range"
                  min={140}
                  max={420}
                  step={20}
                  value={cellSize}
                  onChange={(event) => setCellSize(Number(event.target.value))}
                  aria-label="缩略图大小"
                />
              )}
              <div className="switch" role="tablist">
                <button role="tab" aria-selected={view === "grid"} onClick={() => setView("grid")}>
                  {t.grid}
                </button>
                <button role="tab" aria-selected={view === "loupe"} onClick={() => photos.length && setView("loupe")}>
                  {t.loupe}
                </button>
              </div>
            </div>
            {status && (
              <div className="progress" title={status.label}>
                <i style={{ transform: `scaleX(${status.value})` }} />
                <span className="mono">{status.label}</span>
              </div>
            )}
          </header>

          <main className="stage">
            {photos.length === 0 ? (
              <div className="library-empty">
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
            {showInfo && <Inspector photo={photo} onClose={() => setShowInfo(false)} />}
          </main>

          {showKeys && (
            <footer className="keys">
              <Key caps={["←", "→"]} label={t.keys.browse} />
              <Key caps={["G"]} label={t.keys.grid} />
              <Key caps={["E"]} label={t.keys.loupe} />
              <Key caps={["Z"]} label={t.keys.zoom} />
              <Key caps={["I"]} label={t.keys.info} />
              <Key caps={["Esc"]} label={t.keys.back} />
              <Key caps={["?"]} label={t.keys.help} />
            </footer>
          )}
        </div>
      )}
    </div>
  );
}

function Key({ caps, label }: { caps: string[]; label: string }) {
  return (
    <span className="key">
      {caps.map((cap) => (
        <kbd key={cap}>{cap}</kbd>
      ))}
      <span>{label}</span>
    </span>
  );
}
