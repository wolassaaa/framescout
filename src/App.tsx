import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  api,
  fileUrl,
  inDemo,
  inDesktopApp,
  type CacheProgress,
  type Card,
  type Collection,
  type CopyProgress,
  type ImportDone,
  type OpenedShoot,
  type Photo,
  type Score,
  type Shoot,
  type Subject,
  type SubjectProgress
} from "./api";
import { BurstReview } from "./components/BurstReview";
import { Sweep } from "./components/Sweep";
import { CardImport } from "./components/CardImport";
import { Compare, compareWindow } from "./components/Compare";
import { CopyBar, CopyResult } from "./components/CopyStatus";
import { BurstStrip } from "./components/BurstStrip";
import { Collections } from "./components/Collections";
import { Export } from "./components/Export";
import { FilterBar } from "./components/FilterBar";
import { Finish } from "./components/Finish";
import { Grid, type PointerIntent } from "./components/Grid";
import { Inspector } from "./components/Inspector";
import { Library } from "./components/Library";
import { Loupe } from "./components/Loupe";
import {
  collectionOf,
  defaultFilters,
  burstMates,
  burstStrip,
  framesShown,
  openingFilters,
  distinct,
  flagCounts,
  isFiltering,
  qualityCounts,
  visibleItems,
  type Filters
} from "./lib/filters";
import { exportScopes } from "./lib/export";
import { formatSpan } from "./lib/format";
import { mergeArrivals } from "./lib/ingest";
import { keyOwner } from "./lib/keyboard";
import {
  emptyHistory,
  marksOf,
  planMark,
  record,
  redo,
  undo,
  withMarks,
  type ColorLabel,
  type MarkChange,
  type MarkEdit,
  type Marks
} from "./lib/marks";
import { moveCursor, type NavKey, type View } from "./lib/navigation";
import { saveQueue, type SaveQueue } from "./lib/saves";
import { coverOnly, markTargets } from "./lib/selection";
import { carGroups } from "./lib/triage";
import { bestOfBurst, pickCounts, suggestions } from "./lib/suggest";
import { emptyFlipLog, flipTracker, parseFlipLog, parseFlipMark, summarize, type FlipLog, type FlipTracker } from "./lib/timing";
import { warmFrames, type WarmFrames } from "./lib/warm";
import { t } from "./strings";

const NAV_KEYS = new Set<string>(["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"]);
const PREFETCH_AHEAD = 3;
/** Decoded previews kept after the cursor has moved on, so a step back is instant too. */
const WARM_FRAMES = 8;
const COLOR_KEYS: Record<string, ColorLabel> = { "6": "red", "7": "yellow", "8": "green", "9": "blue" };
const NOTICE_MS = 1800;
const FLIPS_KEY = "framescout-flip-timings";

/** Flip times add up across sessions until they are reset from the inspector. */
function storedFlips(): FlipLog {
  try {
    return parseFlipLog(localStorage.getItem(FLIPS_KEY));
  } catch {
    return emptyFlipLog();
  }
}

/** Element Timing entry: when an image marked with `elementtiming` was first drawn. */
interface ElementPaint extends PerformanceEntry {
  identifier: string;
  renderTime: number;
}

function storeFlips(log: FlipLog) {
  try {
    localStorage.setItem(FLIPS_KEY, JSON.stringify(log));
  } catch {
    // Storage may be unavailable; the times still hold for this session.
  }
}

interface CompareState {
  ids: string[];
  focus: number;
  label: string;
  returnTo: View;
}

function describe(edit: MarkEdit): string {
  switch (edit.kind) {
    case "flag":
      return edit.flag === 1 ? t.keys.keep : edit.flag === -1 ? t.keys.reject : t.keys.unflag;
    case "rating":
      return edit.rating ? "★".repeat(edit.rating) : `0 ★`;
    case "color":
      return t.marks.colors[edit.color];
  }
}

export function App() {
  const [shoots, setShoots] = useState<Shoot[]>([]);
  const [current, setCurrent] = useState<OpenedShoot | null>(null);
  const [cursorId, setCursorId] = useState<string | null>(null);
  const [selection, setSelection] = useState<Set<string>>(new Set());
  const [anchorId, setAnchorId] = useState<string | null>(null);
  const [filters, setFilters] = useState<Filters>(openingFilters);
  const [collections, setCollections] = useState<Collection[]>([]);
  const [collectionsOpen, setCollectionsOpen] = useState(false);
  const [autoAdvance, setAutoAdvance] = useState(true);
  const [compare, setCompare] = useState<CompareState | null>(null);
  const [finishing, setFinishing] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const history = useRef(emptyHistory());
  // Flip timing lives outside React state: measuring must not cause a render.
  const flips = useRef<FlipLog | null>(null);
  flips.current ??= storedFlips();
  const flipTimer = useRef<FlipTracker | null>(null);
  flipTimer.current ??= flipTracker(() => (flips.current ??= emptyFlipLog()));
  const keyAt = useRef(0);
  const [, redraw] = useState(0);
  /** Settles when every mark made so far has been stored. */
  // Marks are stored one save at a time, in the order they were made.
  const saves = useRef<SaveQueue | null>(null);
  saves.current ??= saveQueue((entries) => api.applyMarks(entries.map(([photoId, marks]) => ({ photoId, ...marks }))));
  const lastIndex = useRef(0);
  const [view, setView] = useState<View>("grid");
  const [zoomed, setZoomed] = useState(false);
  const [showSubject, setShowSubject] = useState(false);
  /** Culling by burst: the photo it opened on, and the previews it asks for. */
  const [review, setReview] = useState<{ startAt: string | null; sweep?: boolean } | null>(null);
  const [reviewWanted, setReviewWanted] = useState<string[]>([]);
  // By shoot: a card's shoot can be looked at while another shoot is open.
  const [subjectProgress, setSubjectProgress] = useState<Record<string, SubjectProgress>>({});
  const [showInfo, setShowInfo] = useState(false);
  const [showKeys, setShowKeys] = useState(true);
  /** The row under the grid and the loupe that lays out the burst of the frame under the cursor. */
  const [showStrip, setShowStrip] = useState(true);
  /** The line of what the scorer read on a frame, under each frame in compare and over the loupe. */
  const [showReadings, setShowReadings] = useState(true);
  /** The burst laid open in place: each of its frames has a cell, whatever the stacking and the filters hide. */
  const [openBurst, setOpenBurst] = useState<number | null>(null);
  const [cellSize, setCellSize] = useState(240);
  const [importing, setImporting] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [progress, setProgress] = useState<CacheProgress | null>(null);
  const [readyThumbs, setReadyThumbs] = useState<Set<string>>(new Set());
  const [previews, setPreviews] = useState<Map<string, string>>(new Map());
  const [cards, setCards] = useState<Card[]>([]);
  const [cardOffer, setCardOffer] = useState<Card | null>(null);
  const [copying, setCopying] = useState<{ label: string; progress: CopyProgress | null } | null>(null);
  const [copyDone, setCopyDone] = useState<ImportDone | null>(null);
  const currentRef = useRef<OpenedShoot | null>(null);
  currentRef.current = current;
  const copyingRef = useRef(false);
  copyingRef.current = copying !== null;
  /** The shoot a card import fills opens by itself once, when its first photo lands. */
  const autoOpen = useRef(false);
  const gridShape = useRef({ columns: 1, pageRows: 1 });
  const pending = useRef<{
    thumbs: string[];
    previews: Array<[string, string]>;
    scores: Array<[string, Score]>;
    subjects: Array<[string, Subject]>;
    frame: number | null;
  }>({
    thumbs: [],
    previews: [],
    scores: [],
    subjects: [],
    frame: null
  });

  const photos = useMemo(() => current?.photos ?? [], [current]);
  const picks = useMemo(() => suggestions(photos), [photos]);
  const within = useMemo(() => collectionOf(collections, filters.collection), [collections, filters.collection]);
  /** Each car photo's collection: tells the review and the sheet a burst of several cars. */
  const groups = useMemo(() => carGroups(collections), [collections]);
  const items = useMemo(
    () => visibleItems(photos, filters, picks, within, openBurst),
    [photos, filters, picks, within, openBurst]
  );
  const counts = useMemo(() => flagCounts(photos), [photos]);
  const quality = useMemo(() => qualityCounts(photos), [photos]);
  const pickTotals = useMemo(() => pickCounts(photos, picks), [photos, picks]);
  const cameras = useMemo(() => distinct(photos, "camera"), [photos]);
  const lenses = useMemo(() => distinct(photos, "lens"), [photos]);
  const photoById = useMemo(() => new Map(photos.map((item) => [item.id, item])), [photos]);
  const frameById = useMemo(() => new Map(photos.map((item, index) => [item.id, index])), [photos]);

  // The cursor follows a photo, not a position: filters and marks can move it.
  const cursor = useMemo(() => {
    if (!items.length) return 0;
    const exact = cursorId ? items.findIndex((item) => item.photo.id === cursorId) : -1;
    if (exact >= 0) return exact;
    const target = cursorId ? photoById.get(cursorId) : undefined;
    if (target && filters.stack) {
      const cover = items.findIndex((item) => item.photo.burst === target.burst);
      if (cover >= 0) return cover;
    }
    return Math.min(lastIndex.current, items.length - 1);
  }, [items, cursorId, photoById, filters.stack]);
  lastIndex.current = cursor;
  const photo: Photo | undefined = compare ? photoById.get(compare.ids[compare.focus]) : items[cursor]?.photo;
  const stripOpen = showStrip && !compare && !review && items.length > 0;
  const strip = useMemo(() => (stripOpen && photo ? burstStrip(photos, photo, items) : []), [stripOpen, photo, photos, items]);
  const comparePhotos = useMemo(
    () => (compare ? compare.ids.map((id) => photoById.get(id)).filter((item): item is Photo => Boolean(item)) : []),
    [compare, photoById]
  );

  const setCursor = useCallback((index: number) => setCursorId(items[index]?.photo.id ?? null), [items]);

  const flash = useCallback((message: string) => setNotice(message), []);
  useEffect(() => {
    if (!notice) return;
    const timer = window.setTimeout(() => setNotice(null), NOTICE_MS);
    return () => window.clearTimeout(timer);
  }, [notice]);

  const refreshShoots = useCallback(() => {
    api.listShoots().then(setShoots).catch((reason) => setError(String(reason)));
  }, []);

  const show = useCallback(
    (opened: OpenedShoot) => {
      setCurrent(opened);
      setCursorId(opened.photos[0]?.id ?? null);
      lastIndex.current = 0;
      setSelection(new Set());
      setAnchorId(null);
      setFilters(openingFilters);
      setOpenBurst(null);
      setCompare(null);
      setReview(null);
      setFinishing(false);
      setExporting(false);
      history.current = emptyHistory();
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
      autoOpen.current = false;
      setImporting(true);
      setError(null);
      try {
        const opened = await api.importFolder(path);
        show(opened);
        if (opened.shoot.unreadable) setError(t.unreadable(opened.shoot.unreadable));
      } catch (reason) {
        const message = String(reason);
        setError(t.importRefused[message] ?? message);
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
      // Someone who opened a shoot themselves is not pulled into a card import's.
      autoOpen.current = false;
      api.openShoot(shootId).then(show).catch((reason) => setError(String(reason)));
    },
    [show]
  );

  const backToLibrary = useCallback(() => {
    setCurrent(null);
    setCompare(null);
    setReview(null);
    setFinishing(false);
    setExporting(false);
    setShowInfo(false);
    refreshShoots();
  }, [refreshShoots]);

  // Card import. Photos join the open shoot as they land; marks made in the
  // meantime stay as they are here.
  const refreshCards = useCallback(() => {
    api.listCards().then(setCards).catch(() => setCards([]));
  }, []);

  const takeIn = useCallback((opened: OpenedShoot) => {
    setCurrent((previous) =>
      previous && previous.shoot.id === opened.shoot.id
        ? { ...opened, photos: mergeArrivals(previous.photos, opened.photos) }
        : previous
    );
    setReadyThumbs(
      (previous) => new Set([...previous, ...opened.photos.filter((item) => item.thumbReady).map((item) => item.id)])
    );
  }, []);

  const arrive = useCallback(
    async (shootId: string) => {
      const shown = currentRef.current;
      // Someone looking at another shoot is left there.
      if (shown && shown.shoot.id !== shootId) return;
      if (!shown && !autoOpen.current) return;
      const opened = await api.shootPhotos(shootId);
      if (!currentRef.current && autoOpen.current) {
        autoOpen.current = false;
        show(opened);
      } else takeIn(opened);
    },
    [show, takeIn]
  );

  const settle = useCallback(
    async (shootId: string) => {
      refreshShoots();
      // The open shoot gets its full list, and the cache job fills what is left.
      if (currentRef.current?.shoot.id === shootId) takeIn(await api.openShoot(shootId));
    },
    [refreshShoots, takeIn]
  );

  const startCardImport = useCallback(async (card: Card, dest: string) => {
    setCopying({ label: card.label, progress: null });
    setCopyDone(null);
    autoOpen.current = !currentRef.current;
    try {
      await api.startCardImport(card.root, card.label, dest);
      setCardOffer(null);
    } catch (reason) {
      setCopying(null);
      autoOpen.current = false;
      const message = String(reason);
      setError(message === "import-running" ? t.card.busy : message === "shoot-busy" ? t.card.moving : message);
    }
  }, []);

  const chooseCard = useCallback(async () => {
    if (!inDesktopApp) return;
    const { open } = await import("@tauri-apps/plugin-dialog");
    const selected = await open({ directory: true, multiple: false });
    if (typeof selected !== "string") return;
    try {
      setCardOffer(await api.cardFromFolder(selected));
    } catch (reason) {
      setError(String(reason).includes("no-dcim") ? t.card.noDcim : String(reason));
    }
  }, []);

  useEffect(() => {
    if (!inDesktopApp) return;
    refreshCards();
    api
      .cardImportRunning()
      .then((label) => label && setCopying((previous) => previous ?? { label, progress: null }))
      .catch(() => {});
    // Readers Windows does not announce are found when the window comes back.
    window.addEventListener("focus", refreshCards);
    const subscriptions = [
      api.onCardInserted((card) => {
        setCards((previous) => [...previous.filter((item) => item.root !== card.root), card]);
        if (!copyingRef.current) setCardOffer((offer) => offer ?? card);
      }),
      api.onCardRemoved((root) => {
        setCards((previous) => previous.filter((item) => item.root !== root));
        setCardOffer((offer) => (offer?.root === root ? null : offer));
      }),
      api.onImportProgress((event) => {
        // Also rebuilds the bar in a window reloaded during the copy.
        setCopying((previous) => ({ label: previous?.label ?? event.label, progress: event.progress }));
        if (event.shootId) void arrive(event.shootId).catch((reason) => setError(String(reason)));
      }),
      api.onImportDone((event) => {
        setCopying(null);
        setCopyDone(event);
        autoOpen.current = false;
        refreshCards();
        if (event.shootId) void settle(event.shootId).catch((reason) => setError(String(reason)));
        else refreshShoots();
      })
    ];
    return () => {
      window.removeEventListener("focus", refreshCards);
      subscriptions.forEach((subscription) => void subscription.then((unlisten) => unlisten()));
    };
  }, [refreshCards, refreshShoots, arrive, settle]);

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
      if (batch.scores.length || batch.subjects.length) {
        const scores = new Map(batch.scores.splice(0));
        const subjects = new Map(batch.subjects.splice(0));
        setCurrent((opened) =>
          opened && opened.photos.some((item) => scores.has(item.id) || subjects.has(item.id))
            ? {
                ...opened,
                photos: opened.photos.map((item) => {
                  const score = scores.get(item.id);
                  const subject = subjects.get(item.id);
                  return score || subject ? { ...item, score: score ?? item.score, subject: subject ?? item.subject } : item;
                })
              }
            : opened
        );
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
      api.onScored((event) => {
        pending.current.scores.push([event.photoId, event.score]);
        schedule();
      }),
      api.onCacheProgress(setProgress),
      api.onSubject((event) => {
        pending.current.subjects.push([event.photoId, event.subject]);
        schedule();
      }),
      api.onSubjectProgress((progress) => setSubjectProgress((all) => ({ ...all, [progress.shootId]: progress })))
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

  // In the loupe and compare, make sure the shown previews exist and warm the next few.
  const wanted = useMemo(() => {
    if (review) return reviewWanted;
    if (compare) {
      const { start, shown } = compareWindow(compare.focus, compare.ids.length);
      return compare.ids.slice(start, start + shown + 2);
    }
    if (view !== "loupe" || !items.length) return [];
    return [cursor, ...Array.from({ length: PREFETCH_AHEAD }, (_, step) => cursor + step + 1), cursor - 1]
      .map((index) => items[index]?.photo.id)
      .filter((id): id is string => Boolean(id));
  }, [review, reviewWanted, compare, view, items, cursor]);
  const wantedKey = wanted.join("|");

  useEffect(() => {
    let cancelled = false;
    wanted.forEach((id, order) => {
      if (previews.has(id)) return;
      api
        .ensurePreview(id)
        .then((path) => {
          if (cancelled) return;
          setPreviews((previous) => (previous.has(id) ? previous : new Map(previous).set(id, path)));
        })
        .catch((reason) => order === 0 && setError(String(reason)));
    });
    return () => {
      cancelled = true;
    };
    // `previews` is read, not watched: re-running on every cache event would refetch.
  }, [wantedKey]);

  // Hold those previews decoded as soon as their files exist, whichever way the
  // path arrived (asked for above, or reported by the background cache job).
  const warm = useRef<WarmFrames | null>(null);
  useEffect(() => {
    warm.current ??= warmFrames(WARM_FRAMES);
    warm.current.hold(
      wanted.flatMap((id) => {
        const path = previews.get(id);
        return path ? [fileUrl(path)] : [];
      })
    );
  }, [wantedKey, previews]);

  const onLayout = useCallback((columns: number, pageRows: number) => {
    gridShape.current = { columns, pageRows };
  }, []);

  // Marks change locally at once and are stored in the background; a failed
  // store puts back what the library holds.
  const applyLocal = useCallback((marks: Map<string, Marks>) => {
    setCurrent((previous) => (previous ? { ...previous, photos: withMarks(previous.photos, marks) } : previous));
  }, []);

  const store = useCallback(
    (entries: Array<[string, Marks]>, rollback: Array<[string, Marks]>, onFail?: () => void) => {
      applyLocal(new Map(entries));
      void saves.current?.push(entries, rollback).then((failed) => {
        if (!failed) return;
        applyLocal(new Map(failed.restore));
        onFail?.();
        setError(String(failed.reason));
      });
    },
    [applyLocal]
  );

  const marksStored = useCallback(() => saves.current?.idle() ?? Promise.resolve(), []);

  // After finishing or undoing it: the same shoot with the photos it has now.
  // Filters and the view stay; the marks' undo history starts over.
  const reload = useCallback(async () => {
    if (!current) return;
    const opened = await api.openShoot(current.shoot.id);
    setCurrent(opened);
    setSelection(new Set());
    setAnchorId(null);
    setCompare(null);
    history.current = emptyHistory();
    setReadyThumbs(
      (previous) => new Set([...previous, ...opened.photos.filter((item) => item.thumbReady).map((item) => item.id)])
    );
    refreshShoots();
  }, [current, refreshShoots]);

  const commit = useCallback(
    (changes: MarkChange[]) => {
      if (!changes.length) return;
      history.current = record(history.current, changes);
      store(
        changes.map((change) => [change.id, change.after]),
        changes.map((change) => [change.id, change.before]),
        () => {
          history.current = { ...history.current, past: history.current.past.filter((entry) => entry !== changes) };
        }
      );
    },
    [store]
  );

  /** Undoes or redoes the last change; returns the photos it put back, or null when there was none. */
  const step = useCallback(
    (direction: "undo" | "redo"): string[] | null => {
      const result = direction === "undo" ? undo(history.current) : redo(history.current);
      if (!result) {
        flash(direction === "undo" ? t.nothingToUndo : t.nothingToRedo);
        return null;
      }
      const previous = history.current;
      history.current = result.history;
      const rollback = result.restore.flatMap(([id]): Array<[string, Marks]> => {
        const item = photoById.get(id);
        return item ? [[id, marksOf(item)]] : [];
      });
      store(result.restore, rollback, () => {
        history.current = previous;
      });
      if (!compare && result.ids.length === 1) setCursorId(result.ids[0]);
      flash(direction === "undo" ? t.undone(result.ids.length) : t.redone(result.ids.length));
      return result.ids;
    },
    [store, flash, photoById, compare]
  );

  // A key in the loupe that moves to another frame starts a timed flip. It ends
  // when the browser reports that frame's image as drawn.
  const armFlip = useCallback(
    (id: string | undefined) => {
      if (compare || view !== "loupe" || !id || id === photo?.id) return;
      flipTimer.current?.arm(id, keyAt.current);
    },
    [compare, view, photo?.id]
  );

  useEffect(() => {
    if (!window.PerformanceObserver?.supportedEntryTypes.includes("element")) return;
    const observer = new PerformanceObserver((list) => {
      let timed = false;
      for (const entry of list.getEntries() as ElementPaint[]) {
        const mark = parseFlipMark(entry.identifier);
        // The browser withholds the draw time of some images; now is then the closest later moment.
        if (mark && flipTimer.current?.drawn(mark.photoId, entry.renderTime || performance.now(), mark.standin)) timed = true;
      }
      // Stored when a flip ends; anything counted in between goes along then.
      if (timed && flips.current) storeFlips(flips.current);
    });
    observer.observe({ type: "element" });
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (compare || view !== "loupe") flipTimer.current?.drop();
  }, [compare, view]);

  const resetFlips = useCallback(() => {
    flips.current = emptyFlipLog();
    flipTimer.current?.drop();
    storeFlips(flips.current);
    redraw((value) => value + 1);
  }, []);

  const mark = useCallback(
    (edit: MarkEdit) => {
      let targets: Photo[];
      let fromSelection = false;
      if (compare) targets = photo ? [photo] : [];
      else {
        // Only selected photos still on show: every frame the grid stands for, the
        // ones behind a stack's cover and in a burst laid open too.
        const visible = new Set([...framesShown(photos, filters, picks, within), ...items.map((item) => item.photo.id)]);
        const chosen = markTargets(selection, visible, photo?.id);
        const ids = new Set(chosen.ids);
        targets = photos.filter((item) => ids.has(item.id));
        fromSelection = chosen.fromSelection;
      }
      const { changes, spared } = planMark(targets, edit);
      commit(changes);
      // A batch is done once marked: the next key goes on the photo under the cursor.
      if (fromSelection) setSelection(new Set());
      if (targets.length > 1) flash(t.marked(targets.length - spared, describe(edit), spared));
      const stack = compare || edit.kind !== "flag" ? null : coverOnly(items[cursor], targets.length, fromSelection);
      if (stack !== null && targets[0]) flash(t.markedCover(targets[0].fileName, describe(edit), stack));
      if (edit.kind !== "flag" || !autoAdvance || targets.length !== 1) return;
      if (compare) {
        setCompare((value) => value && { ...value, focus: Math.min(value.ids.length - 1, value.focus + 1) });
      } else {
        const next = items[cursor + 1];
        if (next) {
          armFlip(next.photo.id);
          setCursorId(next.photo.id);
        }
      }
    },
    [compare, photo, selection, photos, filters, picks, within, commit, flash, autoAdvance, items, cursor, armFlip]
  );

  // A selection belongs to what was on show when it was made: another filter,
  // view or shoot drops it, so a later key cannot mark photos out of sight.
  useEffect(() => {
    setSelection((previous) => (previous.size ? new Set() : previous));
  }, [filters, view, current?.shoot.id]);

  const select = useCallback(
    (index: number, intent: PointerIntent) => {
      const id = items[index]?.photo.id;
      if (!id) return;
      if (intent.range && anchorId) {
        const from = items.findIndex((item) => item.photo.id === anchorId);
        const [low, high] = from < 0 ? [index, index] : [Math.min(from, index), Math.max(from, index)];
        const range = items.slice(low, high + 1).map((item) => item.photo.id);
        setSelection((previous) => new Set(intent.toggle ? [...previous, ...range] : range));
      } else if (intent.toggle) {
        setSelection((previous) => {
          const next = new Set(previous);
          // Starting a multi-selection keeps the frame that had the cursor.
          if (next.size === 0 && photo && photo.id !== id) next.add(photo.id);
          if (next.has(id)) next.delete(id);
          else next.add(id);
          return next;
        });
        setAnchorId(id);
      } else {
        setSelection(new Set());
        setAnchorId(id);
      }
      setCursorId(id);
    },
    [items, anchorId, photo]
  );

  const openCompare = useCallback(() => {
    if (!photo) return;
    let ids: string[];
    let label: string;
    if (selection.size >= 2) {
      ids = photos.filter((item) => selection.has(item.id)).map((item) => item.id);
      label = t.compare.selected(ids.length);
    } else {
      ids = burstMates(photos, photo, filters, picks, within);
      label = t.compare.burst(ids.length);
    }
    if (ids.length < 2) {
      flash(t.compare.needMore);
      return;
    }
    setCompare({ ids, focus: Math.max(0, ids.indexOf(photo.id)), label, returnTo: view });
    setZoomed(false);
  }, [photo, selection, photos, filters, picks, within, flash, view]);

  /** Lays the burst of `target` open in place with the cursor on it, or closes it when it is the open one. */
  const toggleBurst = useCallback(
    (target: Photo | undefined) => {
      if (!target) return;
      if (openBurst === target.burst) {
        setOpenBurst(null);
        return;
      }
      if (!photos.some((item) => item.burst === target.burst && item.id !== target.id)) {
        flash(t.strip.alone);
        return;
      }
      setOpenBurst(target.burst);
      setCursorId(target.id);
    },
    [openBurst, photos, flash]
  );

  const closeCompare = useCallback(
    (openLoupe = false) => {
      if (!compare) return;
      setCursorId(compare.ids[compare.focus]);
      setView(openLoupe ? "loupe" : compare.returnTo);
      setCompare(null);
    },
    [compare]
  );

  // The finishing page, the export, the card import, the burst review and the
  // sheet of clear bursts have their own keys; nothing behind them reacts.
  const owner = keyOwner({
    shoot: current !== null,
    photos: current?.photos.length ?? 0,
    card: cardOffer !== null,
    finishing,
    exporting,
    review
  });

  const onKey = (event: KeyboardEvent) => {
    if (event.target instanceof HTMLInputElement || event.target instanceof HTMLSelectElement || event.altKey) return;
    if (owner !== "shoot" && owner !== "library") return;
    if (!current) {
      if (!event.ctrlKey && !event.metaKey && event.key.toLowerCase() === "o") void chooseFolder();
      return;
    }
    const key = event.key.toLowerCase();
    keyAt.current = event.timeStamp;
    if (event.ctrlKey || event.metaKey) {
      if (key === "z" && !event.shiftKey) step("undo");
      else if ((key === "z" && event.shiftKey) || key === "y") step("redo");
      else if (key === "a" && !compare) setSelection(new Set(framesShown(photos, filters, picks, within)));
      else if (key === "e" && photos.length) setExporting(true);
      else return;
      event.preventDefault();
      return;
    }
    if (NAV_KEYS.has(event.key)) {
      event.preventDefault();
      if (compare) {
        const last = compare.ids.length - 1;
        const delta: Record<string, number> = { ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1, PageUp: -4, PageDown: 4 };
        setCompare((value) => {
          if (!value) return value;
          const focus = key === "home" ? 0 : key === "end" ? last : value.focus + (delta[event.key] ?? 0);
          return { ...value, focus: Math.min(last, Math.max(0, focus)) };
        });
        return;
      }
      const { columns, pageRows } = gridShape.current;
      const next = moveCursor(cursor, event.key as NavKey, items.length, view, columns, pageRows);
      armFlip(items[next]?.photo.id);
      setCursor(next);
      return;
    }
    if (/^[0-5]$/.test(key)) mark({ kind: "rating", rating: Number(key) });
    else if (COLOR_KEYS[key]) mark({ kind: "color", color: COLOR_KEYS[key] });
    else
      switch (key) {
        case "p":
          mark({ kind: "flag", flag: 1 });
          break;
        case "x":
          mark({ kind: "flag", flag: -1 });
          break;
        case "u":
          mark({ kind: "flag", flag: 0 });
          break;
        case "c":
          if (compare) closeCompare();
          else openCompare();
          break;
        case "s":
          // S opens the burst under the cursor in place; Shift+S stacks or unstacks every burst.
          if (event.shiftKey) setFilters((value) => ({ ...value, stack: !value.stack }));
          else if (!compare) toggleBurst(photo);
          break;
        case "d":
          setShowReadings((value) => !value);
          break;
        case "g":
          setCompare(null);
          setView("grid");
          setZoomed(false);
          break;
        case "e":
        case "enter":
          if (compare) closeCompare(true);
          else if (items.length) setView("loupe");
          break;
        case "z":
          if (!items.length || compare) break;
          if (view === "grid") {
            setView("loupe");
            setZoomed(true);
          } else setZoomed((value) => !value);
          break;
        case "o":
          setShowSubject((value) => !value);
          break;
        case "b":
          if (!photos.length) break;
          setCompare(null);
          setZoomed(false);
          setReview({ startAt: photo?.id ?? null });
          break;
        case "i":
          setShowInfo((value) => !value);
          break;
        case "t":
          setShowStrip((value) => !value);
          break;
        case "f":
          setFinishing(true);
          break;
        case "?":
        case "/":
          setShowKeys((value) => !value);
          break;
        case "escape":
          if (compare) closeCompare();
          else if (zoomed) setZoomed(false);
          else if (view === "loupe") setView("grid");
          else if (openBurst !== null) setOpenBurst(null);
          else if (selection.size) setSelection(new Set());
          else if (showInfo) setShowInfo(false);
          else backToLibrary();
          break;
        default:
          return;
      }
    event.preventDefault();
  };
  // One listener that always calls the latest handler.
  const keyHandler = useRef(onKey);
  keyHandler.current = onKey;
  useEffect(() => {
    const listener = (event: KeyboardEvent) => keyHandler.current(event);
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, []);

  const isReady = useCallback((photoId: string) => readyThumbs.has(photoId), [readyThumbs]);

  const status = useMemo(() => {
    const shootId = current?.shoot.id;
    if (progress && progress.shootId === shootId && progress.done < progress.total)
      return { label: t.cacheProgress(progress.done, progress.total), value: progress.done / Math.max(1, progress.total) };
    // The detector runs beside the cache job; its progress shows once the cache is done.
    const looking = shootId ? subjectProgress[shootId] : undefined;
    if (looking && looking.done < looking.total)
      return {
        label: t.subject.progress(looking.done, looking.total),
        value: looking.done / Math.max(1, looking.total)
      };
    return null;
  }, [progress, subjectProgress, current?.shoot.id]);

  // The collections are worked out from what the detector has seen: when the
  // shoot opens, every few hundred photos it gets through, at the end, and
  // when photos come or go.
  const collectionsFor = current?.shoot.id ?? null;
  const photoCount = photos.length;
  const looked = collectionsFor ? subjectProgress[collectionsFor] : undefined;
  const lookedStep = looked ? (looked.done >= looked.total ? -1 : Math.floor(looked.done / 400)) : -1;
  useEffect(() => {
    if (!collectionsFor) {
      setCollections([]);
      return;
    }
    let stale = false;
    api
      .carCollections(collectionsFor)
      .then((found) => !stale && setCollections(found))
      .catch(() => !stale && setCollections([]));
    return () => {
      stale = true;
    };
  }, [collectionsFor, lookedStep, photoCount]);

  /** Names the collection `photoId` is in; collections given one name come back as one. */
  const nameCollection = useCallback(
    async (photoId: string, name: string) => {
      if (!collectionsFor) return;
      try {
        setCollections(await api.nameCollection(collectionsFor, photoId, name));
      } catch {
        flash(t.collections.nameFailed);
      }
    },
    [collectionsFor, flash]
  );

  // A detector that could not start is said once; bursts fall back to sharpness.
  const subjectError = current ? subjectProgress[current.shoot.id]?.error : null;
  useEffect(() => {
    if (subjectError) setError(t.subject.failed(subjectError));
  }, [subjectError]);
  // A judge that would not load is said once too: until it loads, a blurred
  // car behind a fence can read as sharp, and the owner should know that.
  const judgeError = current ? subjectProgress[current.shoot.id]?.judgeError : null;
  useEffect(() => {
    if (judgeError) setError(t.subject.judgeFailed(judgeError));
  }, [judgeError]);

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

      {copying && <CopyBar label={copying.label} progress={copying.progress} onStop={() => void api.cancelCardImport()} />}
      {copyDone && <CopyResult done={copyDone} onDismiss={() => setCopyDone(null)} />}

      {!current ? (
        <Library
          shoots={shoots}
          cards={cards}
          importing={importing}
          copying={copying !== null}
          onImport={() => void chooseFolder()}
          onImportCard={setCardOffer}
          onChooseCard={() => void chooseCard()}
          onOpen={openShoot}
        />
      ) : (
        <div className={`workspace view-${compare ? "compare" : view}`}>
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
                  aria-label={t.thumbSize}
                />
              )}
              <div className="switch" role="tablist">
                <button
                  role="tab"
                  aria-selected={!compare && view === "grid"}
                  onClick={() => {
                    setCompare(null);
                    setView("grid");
                  }}
                >
                  {t.grid}
                </button>
                <button
                  role="tab"
                  aria-selected={!compare && view === "loupe"}
                  onClick={() => {
                    if (!items.length) return;
                    setCompare(null);
                    setView("loupe");
                  }}
                >
                  {t.loupe}
                </button>
                <button role="tab" aria-selected={Boolean(compare)} onClick={() => (compare ? closeCompare() : openCompare())}>
                  {t.compare.title}
                </button>
              </div>
              <button className="ghost-button" onClick={() => setExporting(true)} disabled={!photos.length} title={t.export.intro}>
                {t.export.open}
              </button>
              <button className="ghost-button" onClick={() => setFinishing(true)}>
                {t.finish.open}
              </button>
            </div>
            {status && (
              <div className="progress" title={status.label}>
                <i style={{ transform: `scaleX(${status.value})` }} />
                <span className="mono">{status.label}</span>
              </div>
            )}
          </header>

          <div className="filters">
            <FilterBar
              filters={filters}
              counts={counts}
              quality={quality}
              picks={pickTotals}
              shown={items.length}
              cameras={cameras}
              lenses={lenses}
              filtering={isFiltering(filters)}
              collections={collections.length}
              collectionsOpen={collectionsOpen}
              onCollections={setCollectionsOpen}
              selected={selection.size}
              autoAdvance={autoAdvance}
              onChange={setFilters}
              onReset={() => setFilters((value) => ({ ...defaultFilters, stack: value.stack, order: value.order }))}
              onAutoAdvance={setAutoAdvance}
              onClearSelection={() => setSelection(new Set())}
            />
            {collectionsOpen && (
              <Collections
                collections={collections}
                within={within}
                photoById={photoById}
                isReady={isReady}
                onChoose={(collection) => setFilters((value) => ({ ...value, collection }))}
                onName={nameCollection}
              />
            )}
          </div>

          <main className="stage">
            {photos.length === 0 ? (
              <div className="library-empty">
                <h1>{t.emptyShootTitle}</h1>
                <p>{t.emptyShootBody}</p>
              </div>
            ) : review?.sweep ? (
              <Sweep
                photos={photos}
                groups={groups}
                active={owner === "sweep"}
                previews={previews}
                isReady={isReady}
                onWant={setReviewWanted}
                onCommit={commit}
                onUndo={() => step("undo")}
                onNotice={flash}
                onClose={() => setReview({ startAt: null })}
              />
            ) : review ? (
              <BurstReview
                photos={photos}
                startAt={review.startAt}
                groups={groups}
                active={owner === "review"}
                previews={previews}
                isReady={isReady}
                onWant={setReviewWanted}
                onCommit={commit}
                onUndo={() => step("undo")}
                onNotice={flash}
                onClose={(photoId) => {
                  setReview(null);
                  setReviewWanted([]);
                  if (photoId) setCursorId(photoId);
                  setView("grid");
                }}
                onSweep={() => setReview({ startAt: null, sweep: true })}
              />
            ) : compare ? (
              <Compare
                photos={comparePhotos}
                frames={frameById}
                focus={compare.focus}
                label={compare.label}
                previews={previews}
                picks={picks}
                readings={showReadings}
                isReady={isReady}
                onFocus={(focus) => setCompare((value) => value && { ...value, focus })}
                onOpen={(focus) => {
                  setCursorId(compare.ids[focus]);
                  setView("loupe");
                  setCompare(null);
                }}
              />
            ) : items.length === 0 ? (
              <div className="library-empty">
                <h1>{t.filters.nothingTitle}</h1>
                <p>{t.filters.nothingBody}</p>
              </div>
            ) : view === "grid" ? (
              <Grid
                items={items}
                cursor={cursor}
                selection={selection}
                cellSize={cellSize}
                isReady={isReady}
                picks={picks}
                onSelect={select}
                onOpen={(index) => {
                  setCursor(index);
                  setView("loupe");
                }}
                onStack={(index) => toggleBurst(items[index]?.photo)}
                onLayout={onLayout}
              />
            ) : (
              <Loupe
                items={items}
                total={photos.length}
                cursor={cursor}
                previewPath={photo ? previews.get(photo.id) : undefined}
                zoomed={zoomed}
                showSubject={showSubject}
                picks={picks}
                showReadings={showReadings}
                isReady={isReady}
                onSelect={setCursor}
                onToggleZoom={() => setZoomed((value) => !value)}
              />
            )}
            {showInfo && (
              <Inspector
                photo={photo}
                first={bestOfBurst(photo && picks.get(photo.id))}
                subjectModel={current?.subjectModel ?? null}
                flips={flips.current && summarize(flips.current)}
                onResetFlips={resetFlips}
                onClose={() => setShowInfo(false)}
              />
            )}
            {notice && (
              <div className="notice" role="status" key={notice}>
                {notice}
              </div>
            )}
          </main>

          {stripOpen && (
            <BurstStrip
              frames={strip}
              current={photo?.id ?? null}
              picks={picks}
              isReady={isReady}
              open={photo?.burst === openBurst}
              onToggle={() => toggleBurst(photo)}
              onPick={(frame, large) => {
                // A frame behind a cover or a filter has no cell: its burst is laid open so that it has one.
                if (!frame.shown) setOpenBurst(frame.photo.burst);
                setCursorId(frame.photo.id);
                if (large) setView("loupe");
              }}
            />
          )}

          {showKeys && !review && (
            <footer className="keys">
              <Key caps={["P"]} label={t.keys.keep} />
              <Key caps={["X"]} label={t.keys.reject} />
              <Key caps={["U"]} label={t.keys.unflag} />
              <Key caps={["1–5"]} label={t.keys.stars} />
              <Key caps={["6–9"]} label={t.keys.colors} />
              <Key caps={["Ctrl", "Z"]} label={t.keys.undo} />
              <Key caps={["Ctrl", "E"]} label={t.keys.export} />
              <Key caps={["C"]} label={t.keys.compare} />
              <Key caps={["S"]} label={t.keys.stack} />
              <Key caps={["Shift", "S"]} label={t.keys.stackAll} />
              <Key caps={["T"]} label={t.keys.strip} />
              <Key caps={["B"]} label={t.keys.review} />
              <Key caps={["F"]} label={t.keys.finish} />
              <span className="key-rule" aria-hidden />
              <Key caps={["←", "→"]} label={t.keys.browse} />
              <Key caps={["G"]} label={t.keys.grid} />
              <Key caps={["E"]} label={t.keys.loupe} />
              <Key caps={["Z"]} label={t.keys.zoom} />
              <Key caps={["O"]} label={t.keys.subject} />
              <Key caps={["D"]} label={t.keys.readings} />
              <Key caps={["I"]} label={t.keys.info} />
              <Key caps={["Esc"]} label={t.keys.back} />
              <Key caps={["?"]} label={t.keys.help} />
            </footer>
          )}
        </div>
      )}

      {cardOffer && !copying && (
        <CardImport card={cardOffer} onStart={startCardImport} onClose={() => setCardOffer(null)} />
      )}

      {current && exporting && (
        <Export
          scopes={exportScopes(photos, selection, framesShown(photos, filters, picks, within))}
          settled={marksStored}
          onClose={() => setExporting(false)}
        />
      )}
      {current && finishing && (
        <Finish shootId={current.shoot.id} settled={marksStored} onChanged={reload} onClose={() => setFinishing(false)} />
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
