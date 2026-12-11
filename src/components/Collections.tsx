import type { CSSProperties } from "react";
import { fileUrl, type Collection, type Photo } from "../api";
import { t } from "../strings";

interface CollectionsProps {
  collections: Collection[];
  /** The photos of the collection being shown, when one is. */
  within: ReadonlySet<string> | null;
  photoById: Map<string, Photo>;
  isReady: (photoId: string) => boolean;
  /** A photo of the collection to show, or null for every photo. */
  onChoose: (photoId: string | null) => void;
}

/** The part of a thumbnail its subject is in, with a little room around it. */
function onSubject(photo: Photo): CSSProperties {
  const area = photo.subject?.box;
  if (!area) return {};
  const [left, top, width, height] = area;
  const room = 0.02;
  const share = (value: number) => `${(Math.min(1, Math.max(0, value)) * 100).toFixed(1)}%`;
  const inset = [top - room, 1 - left - width - room, 1 - top - height - room, left - room].map(share).join(" ");
  return { objectViewBox: `inset(${inset})` } as CSSProperties;
}

/**
 * The shoot's cars grouped by what they look like, as a row of covers:
 * choosing one shows only its photos. It is a filter; it marks nothing.
 */
export function Collections({ collections, within, photoById, isReady, onChoose }: CollectionsProps) {
  return (
    <div className="collections" role="tablist" aria-label={t.collections.title} title={t.collections.title}>
      {collections.length === 0 && <span className="faint">{t.collections.none}</span>}
      {collections.map((collection) => {
        const cover = photoById.get(collection.cover);
        const chosen = within?.has(collection.cover) ?? false;
        return (
          <button
            key={collection.cover}
            role="tab"
            className="collection"
            aria-selected={chosen}
            aria-label={t.collections.count(collection.photos.length)}
            onClick={() => onChoose(chosen ? null : collection.cover)}
          >
            {cover && isReady(cover.id) ? (
              <img src={fileUrl(cover.thumbPath)} alt="" draggable={false} style={onSubject(cover)} />
            ) : (
              <span className="collection-blank" />
            )}
            <span className="mono">{collection.photos.length.toLocaleString()}</span>
          </button>
        );
      })}
    </div>
  );
}
