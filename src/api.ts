import { convertFileSrc, invoke, isTauri } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { assignBursts } from "./lib/bursts";
import { demoPlan } from "./lib/finish";
import { demoSubject } from "./lib/subject";
import { t } from "./strings";

export interface Shoot {
  id: string;
  root: string;
  name: string;
  importedAt: number;
  photoCount: number;
  rawCount: number;
  rawOnly: number;
  firstCaptured: string | null;
  lastCaptured: string | null;
  coverPath: string | null;
  /** Folders and files the import that returned this shoot could not read. */
  unreadable?: number;
}

export interface Photo {
  id: string;
  shootId: string;
  fileName: string;
  jpegPath: string;
  rawPath: string | null;
  fileSize: number;
  thumbPath: string;
  previewPath: string;
  thumbReady: boolean;
  /** -1 rejected, 0 unflagged, 1 kept. */
  flag: number;
  rating: number;
  color: string | null;
  /** Burst group index in capture order, and how many frames it holds. */
  burst: number;
  burstSize: number;
  capturedAt: string | null;
  camera: string | null;
  lens: string | null;
  focalLength: number | null;
  exposureTime: number | null;
  aperture: number | null;
  iso: number | null;
  width: number | null;
  height: number | null;
  orientation: number;
  /** The quick sharpness pass; null until the photo has been measured. */
  score: Score | null;
  /** What the subject detector made of the photo; null until it has looked, or without a detector. */
  subject?: Subject | null;
}

/** One part of a photo's score: 0 (worst) to 1 (best), the points it gives and what it lost. */
export interface SubjectPart {
  part: "sharpness" | "crisp" | "size" | "whole" | "clear" | "exposure";
  value: number;
  points: number;
  lost: number;
}

/** The subject of a photo and how good the photo is of it. It orders bursts; it decides nothing. */
export interface Subject {
  category: "car" | "people" | "crowd" | "scene";
  /** 0 to 100. */
  score: number;
  /** The subject's box as shares of the frame: left, top, width, height. Null when nothing was found. */
  box: [number, number, number, number] | null;
  /**
   * For what the detector called a car, the judge's chance that it is a racing car, 0 to 1. Under 0.5 the
   * category is "scene": a screen, the fence, a parade truck. Absent for other subjects and before the judge looked.
   */
  racing?: number | null;
  parts: SubjectPart[];
  /**
   * For a car, the CLIP judge's chance that it is sharp rather than blurred,
   * 0 to 1; read against `rank.JUDGE_LINES`. A fence in front does not fool
   * it. Null when the judge did not run.
   */
  sharp?: number | null;
  /** The edge measure (as `Score.focusEdge`) over the subject's box; null without a box. */
  edge?: number | null;
}

export interface SubjectEvent {
  photoId: string;
  subject: Subject;
}

/** Photos of cars that look alike: one team's car, without anyone naming it. */
export interface Collection {
  /** The photo that stands for the group. */
  cover: string;
  photos: string[];
  /** What the person calls the group; groups given one name are one collection. */
  name?: string | null;
  /** For a group without a name: the name of the named group it looks most like, when much alike. */
  alike?: string | null;
}

/** What an export would copy. Nothing has been written. */
export interface ExportPlan {
  photos: number;
  /** Of those, the ones with a RAW beside the JPEG. */
  raws: number;
  jpegBytes: number;
  rawBytes: number;
  /** Photos whose JPEG is no longer where the library has it. */
  missing: number;
}

export interface ExportProgress {
  photosDone: number;
  photos: number;
}

export interface ExportReport {
  dest: string;
  /** Photos whose every wanted file is in the folder now. */
  photos: number;
  copiedFiles: number;
  /** Files that were in the folder already, with the same bytes. */
  alreadyThere: number;
  /** Photos copied under a numbered name, beside another file of theirs. */
  renamed: number;
  bytes: number;
  failed: Array<{ file: string; reason: string }>;
  stopped: boolean;
}

/** How far the detector is through a shoot, or why it could not start. */
export interface SubjectProgress {
  shootId: string;
  done: number;
  total: number;
  error: string | null;
  /** Why the CLIP judge would not load, when its files are here and it would not. */
  judgeError: string | null;
}

/** What the quick pass suggests. Only a suggestion: the flag is the decision. */
export type Verdict = "keep" | "review" | "reject";
export type Reason =
  | "blurry"
  | "soft"
  | "smeared"
  | "underexposed"
  | "overexposed"
  | "panning-protected";

export interface Score {
  /** Sharpness of the sharpest part of the frame (Laplacian variance on a 1600-pixel proxy). */
  sharpness: number;
  /** Sharpness of the frame as a whole. */
  whole: number;
  /** Sharpness at the AF points the camera reports in focus; null when the photo names none. */
  focus?: number | null;
  /** The box around those AF points, as upright shares of the frame: left, top, width, height. */
  focusBox?: [number, number, number, number] | null;
  /**
   * Whether it is sharp at those points whatever the texture: edge strength
   * in the weakest direction over the local contrast, at preview size; read
   * against `rank.EDGE_LINES` (a car's lines sit higher). Null without AF points.
   */
  focusEdge?: number | null;
  verdict: Verdict;
  reasons: Reason[];
}

export interface ScoredEvent {
  photoId: string;
  score: Score;
}

export interface OpenedShoot {
  shoot: Shoot;
  photos: Photo[];
  /** The detector that scores the photos ("OWLv2", "YOLOX"); null when there is none. */
  subjectModel?: string | null;
}

export interface MarkUpdate {
  photoId: string;
  flag: number;
  rating: number;
  color: string | null;
}

/** Why FrameScout will not touch the files on a volume. */
export type Refusal =
  | "removable-media"
  | "network"
  | "no-recycle-bin"
  | "bin-disabled"
  | "too-large"
  | "bin-full"
  | "unsupported";

/** What finishing a shoot would do; nothing has happened yet. */
export interface FinishPlan {
  kept: number;
  rejected: number;
  unflagged: number;
  /** Files of the rejected photos (JPEG, RAW, sidecars) and their total size. */
  recycleFiles: number;
  recycleBytes: number;
  recycleRefused: Refusal | null;
  /** Rejected photos whose JPEG is no longer in the folder. */
  missing: number;
  /** Photos whose marks would go into a sidecar, and how many of those sidecars exist already. */
  sidecars: number;
  sidecarsExisting: number;
  /** Marked photos without a RAW: Lightroom does not read a sidecar for a JPEG. */
  jpegOnly: number;
  writeRefused: Refusal | null;
  /** A fingerprint of what was counted; finishing runs only while it still holds. */
  token: string;
}

/** The language of the colour label names written to XMP; it must match Lightroom's label set. */
export type LabelNames = "chinese" | "english";

/**
 * Where rejected photos are moved: the folder `确定删除` at the root of their
 * own drive, or the Windows Recycle Bin.
 */
export type Destination = "holding" | "recycle-bin";

export interface FinishOptions {
  recycle: boolean;
  writeSidecars: boolean;
  labelNames: LabelNames;
  destination: Destination;
}

/** A drive's holding folder and what is in it now. */
export interface Held {
  path: string;
  /** The folder is made by the first move. */
  exists: boolean;
  files: number;
  bytes: number;
}

/** Photos moved so far by the finishing run of a shoot. */
export interface FinishProgress {
  shootId: string;
  done: number;
  total: number;
}

/** A file left as it was: a short code the interface has words for, or the system's own message. */
export interface Problem {
  fileName: string;
  reason: string;
}

export interface FinishReport {
  /** Hand this to `undoFinish`; null when nothing changed. */
  batchId: string | null;
  recycledPhotos: number;
  recycledFiles: number;
  recycledBytes: number;
  recycleRefused: Refusal | null;
  recycleFailed: Problem[];
  recycleSkipped: number;
  /** Files neither in place nor known to be in the bin. Expected to be empty. */
  lost: string[];
  sidecarsCreated: number;
  sidecarsMerged: number;
  sidecarsUnchanged: number;
  sidecarFailed: Problem[];
  jpegOnly: number;
  writeRefused: Refusal | null;
}

/** The latest finishing run that can still be taken back. */
export interface FinishSummary {
  batchId: string;
  createdAt: number;
  recycledPhotos: number;
  recycledFiles: number;
  recycledBytes: number;
  sidecars: number;
  /** Where the run moved its rejects. */
  destination: Destination;
}

export interface UndoReport {
  restoredPhotos: number;
  restoredFiles: number;
  notRestored: Problem[];
  sidecarsReverted: number;
  sidecarsKept: Problem[];
  /** Everything that could be taken back has been. */
  complete: boolean;
}

/** A memory card, or a folder holding a camera's DCIM folder. */
export interface Card {
  root: string;
  label: string;
  /** Photos with a JPEG. */
  photos: number;
  /** RAW files without a JPEG: copied, not shown. */
  rawOnly: number;
  /** Photo files (JPEG and RAW) and their total size: what an import copies. */
  files: number;
  bytes: number;
  /** Videos and the camera's own files in DCIM. Not copied. */
  otherFiles: number;
  firstCaptured: string | null;
}

/** What a card import would do; nothing has been written yet. */
export interface CopyPlan {
  source: string;
  dest: string;
  photos: number;
  files: number;
  bytes: number;
  /** Files already at the destination with the same size; compared by hash and skipped when equal. */
  alreadyThere: number;
  /** Destination files with other contents. Their photos are left out; nothing is replaced. */
  conflicts: string[];
  keepsFolders: boolean;
  otherFiles: number;
}

export interface CopyProgress {
  photosDone: number;
  photos: number;
  bytesDone: number;
  bytes: number;
  failed: number;
}

export interface CopyReport {
  dest: string;
  /** Photos whose every file is at the destination and matches the card. */
  photos: number;
  copiedFiles: number;
  alreadyThere: number;
  bytes: number;
  failed: Problem[];
  /** "card-removed" or "cancelled" when the copy ended early. */
  stopped: string | null;
  /** Every file with its hash. */
  manifest: string;
}

export interface ImportProgress {
  /** The card's label. */
  label: string;
  progress: CopyProgress;
  shootId: string | null;
}

export interface ImportDone {
  report: CopyReport | null;
  shootId: string | null;
  error: string | null;
}

export interface DerivedEvent {
  photoId: string;
  kind: "thumb" | "preview";
  path: string;
}

export interface CacheProgress {
  shootId: string;
  done: number;
  total: number;
}

interface Backend {
  listShoots(): Promise<Shoot[]>;
  importFolder(path: string): Promise<OpenedShoot>;
  openShoot(shootId: string): Promise<OpenedShoot>;
  ensurePreview(photoId: string): Promise<string>;
  applyMarks(updates: MarkUpdate[]): Promise<void>;
  finishPlan(shootId: string, destination: Destination): Promise<FinishPlan>;
  /** `token` is the one of the plan the user confirmed. */
  finish(shootId: string, options: FinishOptions, token: string): Promise<FinishReport>;
  lastFinish(shootId: string): Promise<FinishSummary | null>;
  undoFinish(batchId: string): Promise<UndoReport>;
  /** The holding folder of the shoot's drive; null where files are never moved. */
  holdingFolder(shootId: string): Promise<Held | null>;
  /** Shows that folder in Explorer. */
  openHoldingFolder(shootId: string): Promise<void>;
  onFinishProgress(handler: (event: FinishProgress) => void): Promise<UnlistenFn>;
  onDerived(handler: (event: DerivedEvent) => void): Promise<UnlistenFn>;
  onScored(handler: (event: ScoredEvent) => void): Promise<UnlistenFn>;
  onCacheProgress(handler: (event: CacheProgress) => void): Promise<UnlistenFn>;
  onSubject(handler: (event: SubjectEvent) => void): Promise<UnlistenFn>;
  onSubjectProgress(handler: (event: SubjectProgress) => void): Promise<UnlistenFn>;
  listCards(): Promise<Card[]>;
  cardFromFolder(path: string): Promise<Card>;
  planCardImport(cardRoot: string, photoRoot: string, date: string, name: string): Promise<CopyPlan>;
  startCardImport(cardRoot: string, label: string, dest: string): Promise<void>;
  cancelCardImport(): Promise<void>;
  /** The label of the card being imported, if an import runs. */
  cardImportRunning(): Promise<string | null>;
  /** The shoot's photos now, without restarting the cache job (used during a card import). */
  shootPhotos(shootId: string): Promise<OpenedShoot>;
  /** The shoot's cars grouped by look, largest first; empty until the detector has looked at them. */
  carCollections(shootId: string): Promise<Collection[]>;
  /** Calls the collection `photoId` is in `name` (empty: no name). Returns the shoot's collections. */
  nameCollection(shootId: string, photoId: string, name: string): Promise<Collection[]>;
  exportPlan(photoIds: string[]): Promise<ExportPlan>;
  /** Copies the photos into `dest`; the photos are only read and nothing there is overwritten. */
  exportPhotos(photoIds: string[], dest: string, withRaw: boolean): Promise<ExportReport>;
  cancelExport(): Promise<void>;
  onExportProgress(handler: (event: ExportProgress) => void): Promise<UnlistenFn>;
  onCardInserted(handler: (card: Card) => void): Promise<UnlistenFn>;
  onCardRemoved(handler: (root: string) => void): Promise<UnlistenFn>;
  onImportProgress(handler: (event: ImportProgress) => void): Promise<UnlistenFn>;
  onImportDone(handler: (event: ImportDone) => void): Promise<UnlistenFn>;
}

export const inDesktopApp = isTauri();

/**
 * Browser-only demo for working on the interface without the desktop shell.
 * It reads `.demo/manifest.json`, which `export_demo` builds from real folders,
 * and is only available from the Vite dev server.
 */
export const inDemo = !inDesktopApp && import.meta.env.DEV;

const desktopBackend: Backend = {
  listShoots: () => invoke<Shoot[]>("list_shoots"),
  importFolder: (path) => invoke<OpenedShoot>("import_folder", { path }),
  openShoot: (shootId) => invoke<OpenedShoot>("open_shoot", { shootId }),
  ensurePreview: (photoId) => invoke<string>("ensure_preview", { photoId }),
  applyMarks: (updates) => invoke<void>("apply_marks", { updates }),
  finishPlan: (shootId, destination) => invoke<FinishPlan>("finish_plan", { shootId, destination }),
  finish: (shootId, options, token) => invoke<FinishReport>("finish_shoot", { shootId, options, token }),
  lastFinish: (shootId) => invoke<FinishSummary | null>("last_finish", { shootId }),
  undoFinish: (batchId) => invoke<UndoReport>("undo_finish", { batchId }),
  holdingFolder: (shootId) => invoke<Held | null>("holding_folder", { shootId }),
  openHoldingFolder: (shootId) => invoke<void>("open_holding_folder", { shootId }),
  onFinishProgress: (handler) => listen<FinishProgress>("finish-progress", (event) => handler(event.payload)),
  onDerived: (handler) => listen<DerivedEvent>("derived", (event) => handler(event.payload)),
  onScored: (handler) => listen<ScoredEvent>("scored", (event) => handler(event.payload)),
  onCacheProgress: (handler) => listen<CacheProgress>("cache-progress", (event) => handler(event.payload)),
  onSubject: (handler) => listen<SubjectEvent>("subject", (event) => handler(event.payload)),
  onSubjectProgress: (handler) => listen<SubjectProgress>("subject-progress", (event) => handler(event.payload)),
  listCards: () => invoke<Card[]>("list_cards"),
  cardFromFolder: (path) => invoke<Card>("card_from_folder", { path }),
  planCardImport: (cardRoot, photoRoot, date, name) =>
    invoke<CopyPlan>("plan_card_import", { cardRoot, photoRoot, date, name }),
  startCardImport: (cardRoot, label, dest) => invoke<void>("start_card_import", { cardRoot, label, dest }),
  cancelCardImport: () => invoke<void>("cancel_card_import"),
  cardImportRunning: () => invoke<string | null>("card_import_running"),
  shootPhotos: (shootId) => invoke<OpenedShoot>("shoot_photos", { shootId }),
  carCollections: (shootId) => invoke<Collection[]>("car_collections", { shootId }),
  nameCollection: (shootId, photoId, name) => invoke<Collection[]>("name_collection", { shootId, photoId, name }),
  exportPlan: (photoIds) => invoke<ExportPlan>("export_plan", { photoIds }),
  exportPhotos: (photoIds, dest, withRaw) => invoke<ExportReport>("export_photos", { photoIds, dest, withRaw }),
  cancelExport: () => invoke<void>("cancel_export"),
  onExportProgress: (handler) => listen<ExportProgress>("export-progress", (event) => handler(event.payload)),
  onCardInserted: (handler) => listen<Card>("card-inserted", (event) => handler(event.payload)),
  onCardRemoved: (handler) => listen<string>("card-removed", (event) => handler(event.payload)),
  onImportProgress: (handler) => listen<ImportProgress>("import-progress", (event) => handler(event.payload)),
  onImportDone: (handler) => listen<ImportDone>("import-done", (event) => handler(event.payload))
};

const noCards = async () => {
  throw new Error(t.demo.noCards);
};

interface DemoManifest {
  shoots: Shoot[];
  photos: Record<string, Photo[]>;
  /** Present when the demo was exported from the app's own library. */
  collections?: Record<string, Collection[]>;
}

const DEMO_MARKS_KEY = "framescout-demo-marks";

/** Demo decisions live in this browser's storage, so a reload keeps them. */
function demoMarks(): Record<string, Omit<MarkUpdate, "photoId">> {
  try {
    return JSON.parse(localStorage.getItem(DEMO_MARKS_KEY) ?? "{}");
  } catch {
    return {};
  }
}

let manifest: Promise<DemoManifest> | null = null;
const demoManifest = (): Promise<DemoManifest> =>
  (manifest ??= fetch("/demo/manifest.json")
    .then((response) => response.json() as Promise<DemoManifest>)
    .then((data) => {
      const marks = demoMarks();
      for (const [shootId, photos] of Object.entries(data.photos)) {
        data.photos[shootId] = assignBursts(
          photos.map((photo) => ({
            ...photo,
            score: photo.score ?? null,
            // No detector runs in the browser: a made-up score stands in.
            subject: photo.subject ?? demoSubject({ score: photo.score ?? null }),
            ...(marks[photo.id] ?? { flag: 0, rating: 0, color: null })
          }))
        );
      }
      return data;
    }));

/** Demo finishing runs: the photos as they were, so undo can put them back. No file is touched. */
const demoRuns = new Map<string, { shootId: string; before: Photo[]; summary: FinishSummary }>();

const demoBackend: Backend = {
  listShoots: async () => (await demoManifest()).shoots,
  importFolder: async () => {
    throw new Error(t.demo.noImport);
  },
  openShoot: async (shootId) => {
    const data = await demoManifest();
    const shoot = data.shoots.find((item) => item.id === shootId);
    if (!shoot) throw new Error(`unknown shoot ${shootId}`);
    return { shoot, photos: (data.photos[shootId] ?? []).map((photo) => ({ ...photo })), subjectModel: t.demo.model };
  },
  ensurePreview: async (photoId) => {
    const photo = Object.values((await demoManifest()).photos)
      .flat()
      .find((item) => item.id === photoId);
    if (!photo) throw new Error(`unknown photo ${photoId}`);
    return photo.previewPath;
  },
  applyMarks: async (updates) => {
    const data = await demoManifest();
    const marks = demoMarks();
    const byId = new Map(updates.map((update) => [update.photoId, update]));
    for (const photos of Object.values(data.photos)) {
      for (const photo of photos) {
        const update = byId.get(photo.id);
        if (!update) continue;
        Object.assign(photo, { flag: update.flag, rating: update.rating, color: update.color });
        marks[photo.id] = { flag: update.flag, rating: update.rating, color: update.color };
      }
    }
    try {
      localStorage.setItem(DEMO_MARKS_KEY, JSON.stringify(marks));
    } catch {
      // Storage may be unavailable; the marks still hold for this page.
    }
  },
  finishPlan: async (shootId) => demoPlan((await demoManifest()).photos[shootId] ?? []),
  finish: async (shootId, options) => {
    const data = await demoManifest();
    const before = data.photos[shootId] ?? [];
    const plan = demoPlan(before);
    const batchId = `demo-${demoRuns.size + 1}`;
    const report: FinishReport = {
      batchId,
      recycledPhotos: options.recycle ? plan.rejected : 0,
      recycledFiles: options.recycle ? plan.recycleFiles : 0,
      recycledBytes: options.recycle ? plan.recycleBytes : 0,
      recycleRefused: null,
      recycleFailed: [],
      recycleSkipped: 0,
      lost: [],
      sidecarsCreated: options.writeSidecars ? plan.sidecars : 0,
      sidecarsMerged: 0,
      sidecarsUnchanged: 0,
      sidecarFailed: [],
      jpegOnly: options.writeSidecars ? plan.jpegOnly : 0,
      writeRefused: null
    };
    if (options.recycle) data.photos[shootId] = before.filter((photo) => photo.flag !== -1);
    demoRuns.set(batchId, {
      shootId,
      before,
      summary: {
        batchId,
        createdAt: Math.floor(Date.now() / 1000),
        recycledPhotos: report.recycledPhotos,
        recycledFiles: report.recycledFiles,
        recycledBytes: report.recycledBytes,
        sidecars: report.sidecarsCreated,
        destination: options.destination
      }
    });
    return report;
  },
  lastFinish: async (shootId) =>
    [...demoRuns.values()].reverse().find((run) => run.shootId === shootId)?.summary ?? null,
  undoFinish: async (batchId) => {
    const run = demoRuns.get(batchId);
    if (!run) throw new Error(`unknown finishing run ${batchId}`);
    const data = await demoManifest();
    // Photos that stayed keep the marks made since; the rejects come back as they were.
    const current = new Map((data.photos[run.shootId] ?? []).map((photo) => [photo.id, photo]));
    data.photos[run.shootId] = run.before.map((photo) => current.get(photo.id) ?? photo);
    demoRuns.delete(batchId);
    return {
      restoredPhotos: run.summary.recycledPhotos,
      restoredFiles: run.summary.recycledFiles,
      notRestored: [],
      sidecarsReverted: run.summary.sidecars,
      sidecarsKept: [],
      complete: true
    };
  },
  onDerived: async () => () => {},
  onScored: async () => () => {},
  onCacheProgress: async () => () => {},
  listCards: async () => [],
  cardFromFolder: noCards,
  planCardImport: noCards,
  startCardImport: noCards,
  cancelCardImport: async () => {},
  cardImportRunning: async () => null,
  shootPhotos: (shootId) => demoBackend.openShoot(shootId),
  carCollections: async (shootId) => (await demoManifest()).collections?.[shootId] ?? [],
  // The demo keeps a name on the one group; joining groups of one name is the library's work.
  nameCollection: async (shootId, photoId, name) => {
    const collections = (await demoManifest()).collections?.[shootId] ?? [];
    const named = collections.find((collection) => collection.photos.includes(photoId));
    if (named) named.name = name.trim() || null;
    return [...collections];
  },
  exportPlan: async (photoIds) => {
    const wanted = new Set(photoIds);
    const photos = Object.values((await demoManifest()).photos)
      .flat()
      .filter((photo) => wanted.has(photo.id));
    return {
      photos: photos.length,
      raws: photos.filter((photo) => photo.rawPath).length,
      jpegBytes: photos.reduce((sum, photo) => sum + photo.fileSize, 0),
      rawBytes: 0,
      missing: 0
    };
  },
  exportPhotos: async () => {
    throw new Error(t.demo.noExport);
  },
  cancelExport: async () => {},
  onExportProgress: async () => () => {},
  onSubject: async () => () => {},
  onSubjectProgress: async () => () => {},
  holdingFolder: async () => null,
  openHoldingFolder: async () => {},
  onFinishProgress: async () => () => {},
  onCardInserted: async () => () => {},
  onCardRemoved: async () => () => {},
  onImportProgress: async () => () => {},
  onImportDone: async () => () => {}
};

export const api: Backend = inDesktopApp ? desktopBackend : demoBackend;

/** Local cache file → URL the webview can load. */
export const fileUrl = (path: string) => (inDesktopApp ? convertFileSrc(path) : path);
