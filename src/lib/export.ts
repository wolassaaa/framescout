import type { Photo } from "../api";

/** Which photos an export takes. */
export type ExportScope = "selected" | "starred" | "kept" | "shown";

export const EXPORT_SCOPES: ExportScope[] = ["selected", "starred", "kept", "shown"];

/**
 * The photos each scope would export, in the shoot's order: the selection,
 * the starred ones (not those rejected since), the kept ones, and what the
 * filters show (`shown`, every frame of a stacked burst included).
 */
export function exportScopes(photos: Photo[], selection: ReadonlySet<string>, shown: string[]): Record<ExportScope, string[]> {
  const visible = new Set(shown);
  const ids = (wanted: (photo: Photo) => boolean) => photos.filter(wanted).map((photo) => photo.id);
  return {
    selected: ids((photo) => selection.has(photo.id)),
    starred: ids((photo) => photo.rating > 0 && photo.flag !== -1),
    kept: ids((photo) => photo.flag === 1),
    shown: ids((photo) => visible.has(photo.id))
  };
}

/** The scope the export opens on: the first that has photos, the selection before the stars. */
export function firstScope(scopes: Record<ExportScope, string[]>): ExportScope {
  return EXPORT_SCOPES.find((scope) => scopes[scope].length > 0) ?? "shown";
}

const RAW_KEY = "framescout.export.raw";
const FOLDER_KEY = "framescout.export.folder";

/** Whether the last export took the RAWs along (off until the person asks). */
export function storedWithRaw(storage: Pick<Storage, "getItem"> | undefined = globalThis.localStorage): boolean {
  try {
    return storage?.getItem(RAW_KEY) === "1";
  } catch {
    return false;
  }
}

/** The folder the last export went to, to open the folder picker there. */
export function storedFolder(storage: Pick<Storage, "getItem"> | undefined = globalThis.localStorage): string | null {
  try {
    return storage?.getItem(FOLDER_KEY) ?? null;
  } catch {
    return null;
  }
}

export function storeExportChoice(
  choice: { withRaw?: boolean; folder?: string },
  storage: Pick<Storage, "setItem"> | undefined = globalThis.localStorage
) {
  try {
    if (choice.withRaw !== undefined) storage?.setItem(RAW_KEY, choice.withRaw ? "1" : "0");
    if (choice.folder !== undefined) storage?.setItem(FOLDER_KEY, choice.folder);
  } catch {
    // Storage may be unavailable; the choice still holds for this export.
  }
}
