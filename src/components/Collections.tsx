import { useEffect, useState, type CSSProperties } from "react";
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
  /** Names the collection the photo is in; an empty name takes the name away. */
  onName: (photoId: string, name: string) => Promise<void>;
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
 * The chosen one can be given a name, and groups given one name are one.
 */
export function Collections({ collections, within, photoById, isReady, onChoose, onName }: CollectionsProps) {
  const chosen = within ? collections.find((collection) => within.has(collection.cover)) : undefined;
  const chosenName = chosen?.name ?? "";
  const [name, setName] = useState(chosenName);
  // Another group chosen, or the name stored: the box shows what the library has.
  useEffect(() => setName(chosenName), [chosen?.cover, chosenName]);
  // The names other groups have: one car often comes out as several groups,
  // and giving them one name is how they become one. The name of the group
  // this one looks most like comes first.
  const offered = chosen?.alike ?? null;
  const others = [...new Set(collections.flatMap((collection) => collection.name ?? []))]
    .filter((other) => other !== chosenName)
    .sort((a, b) => Number(b === offered) - Number(a === offered));

  return (
    <div className="collections" role="tablist" aria-label={t.collections.title} title={t.collections.title}>
      {collections.length === 0 && <span className="faint">{t.collections.none}</span>}
      {chosen && (
        <label className="collection-name" title={t.collections.nameTitle}>
          {t.collections.nameLabel}
          <input
            type="text"
            value={name}
            maxLength={40}
            placeholder={t.collections.namePlaceholder}
            onChange={(event) => setName(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                void onName(chosen.cover, name);
                event.currentTarget.blur();
              } else if (event.key === "Escape") {
                setName(chosenName);
                event.currentTarget.blur();
              }
            }}
          />
        </label>
      )}
      {chosen && others.length > 0 && (
        <span className="collection-names">
          <span className="faint">{offered ? t.collections.looksLike : t.collections.sameAs}</span>
          {others.map((other) => (
            <button
              key={other}
              type="button"
              className={`collection-same${other === offered ? " is-offered" : ""}`}
              title={other === offered ? t.collections.offeredTitle(other) : t.collections.sameAsTitle(other)}
              onClick={() => void onName(chosen.cover, other)}
            >
              {other}
            </button>
          ))}
        </span>
      )}
      {collections.map((collection) => {
        const cover = photoById.get(collection.cover);
        const chosen = within?.has(collection.cover) ?? false;
        return (
          <button
            key={collection.cover}
            role="tab"
            className="collection"
            aria-selected={chosen}
            aria-label={
              collection.name
                ? t.collections.named(collection.name, collection.photos.length)
                : collection.alike
                  ? t.collections.countAlike(collection.photos.length, collection.alike)
                  : t.collections.count(collection.photos.length)
            }
            title={!collection.name && collection.alike ? t.collections.hintTitle(collection.alike) : undefined}
            onClick={() => onChoose(chosen ? null : collection.cover)}
          >
            {cover && isReady(cover.id) ? (
              <img src={fileUrl(cover.thumbPath)} alt="" draggable={false} style={onSubject(cover)} />
            ) : (
              <span className="collection-blank" />
            )}
            {collection.name && <span className="collection-label">{collection.name}</span>}
            {!collection.name && collection.alike && (
              <span className="collection-label is-hint">{t.collections.hint(collection.alike)}</span>
            )}
            <span className="mono">{collection.photos.length.toLocaleString()}</span>
          </button>
        );
      })}
    </div>
  );
}
