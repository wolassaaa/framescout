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

export const inDesktopApp = isTauri();

export const api = {
  listShoots: () => invoke<Shoot[]>("list_shoots"),
  importFolder: (path: string) => invoke<OpenedShoot>("import_folder", { path }),
  openShoot: (shootId: string) => invoke<OpenedShoot>("open_shoot", { shootId }),
  ensurePreview: (photoId: string) => invoke<string>("ensure_preview", { photoId }),
  onDerived: (handler: (event: DerivedEvent) => void): Promise<UnlistenFn> =>
    listen<DerivedEvent>("derived", (event) => handler(event.payload)),
  onCacheProgress: (handler: (event: CacheProgress) => void): Promise<UnlistenFn> =>
    listen<CacheProgress>("cache-progress", (event) => handler(event.payload))
};

/** Local cache file → URL the webview can load. */
export const fileUrl = (path: string) => convertFileSrc(path);
