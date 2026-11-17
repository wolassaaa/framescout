import { convertFileSrc, invoke, isTauri } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { assignBursts } from "./lib/bursts";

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
}

export interface OpenedShoot {
  shoot: Shoot;
  photos: Photo[];
}

export interface MarkUpdate {
  photoId: string;
  flag: number;
  rating: number;
  color: string | null;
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
  onDerived(handler: (event: DerivedEvent) => void): Promise<UnlistenFn>;
  onCacheProgress(handler: (event: CacheProgress) => void): Promise<UnlistenFn>;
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
  onDerived: (handler) => listen<DerivedEvent>("derived", (event) => handler(event.payload)),
  onCacheProgress: (handler) => listen<CacheProgress>("cache-progress", (event) => handler(event.payload))
};

interface DemoManifest {
  shoots: Shoot[];
  photos: Record<string, Photo[]>;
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
          photos.map((photo) => ({ ...photo, ...(marks[photo.id] ?? { flag: 0, rating: 0, color: null }) }))
        );
      }
      return data;
    }));

const demoBackend: Backend = {
  listShoots: async () => (await demoManifest()).shoots,
  importFolder: async () => {
    throw new Error("演示模式不能导入，请在桌面程序中使用。");
  },
  openShoot: async (shootId) => {
    const data = await demoManifest();
    const shoot = data.shoots.find((item) => item.id === shootId);
    if (!shoot) throw new Error(`unknown shoot ${shootId}`);
    return { shoot, photos: (data.photos[shootId] ?? []).map((photo) => ({ ...photo })) };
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
  onDerived: async () => () => {},
  onCacheProgress: async () => () => {}
};

export const api: Backend = inDesktopApp ? desktopBackend : demoBackend;

/** Local cache file → URL the webview can load. */
export const fileUrl = (path: string) => (inDesktopApp ? convertFileSrc(path) : path);
