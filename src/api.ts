import { convertFileSrc, invoke, isTauri } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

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
  onDerived: (handler) => listen<DerivedEvent>("derived", (event) => handler(event.payload)),
  onCacheProgress: (handler) => listen<CacheProgress>("cache-progress", (event) => handler(event.payload))
};

interface DemoManifest {
  shoots: Shoot[];
  photos: Record<string, Photo[]>;
}

let manifest: Promise<DemoManifest> | null = null;
const demoManifest = (): Promise<DemoManifest> =>
  (manifest ??= fetch("/demo/manifest.json").then((response) => response.json() as Promise<DemoManifest>));

const demoBackend: Backend = {
  listShoots: async () => (await demoManifest()).shoots,
  importFolder: async () => {
    throw new Error("演示模式不能导入，请在桌面程序中使用。");
  },
  openShoot: async (shootId) => {
    const data = await demoManifest();
    const shoot = data.shoots.find((item) => item.id === shootId);
    if (!shoot) throw new Error(`unknown shoot ${shootId}`);
    return { shoot, photos: data.photos[shootId] ?? [] };
  },
  ensurePreview: async (photoId) => {
    const photo = Object.values((await demoManifest()).photos)
      .flat()
      .find((item) => item.id === photoId);
    if (!photo) throw new Error(`unknown photo ${photoId}`);
    return photo.previewPath;
  },
  onDerived: async () => () => {},
  onCacheProgress: async () => () => {}
};

export const api: Backend = inDesktopApp ? desktopBackend : demoBackend;

/** Local cache file → URL the webview can load. */
export const fileUrl = (path: string) => (inDesktopApp ? convertFileSrc(path) : path);
