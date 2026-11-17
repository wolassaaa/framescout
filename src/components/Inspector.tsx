import type { Photo } from "../api";
import { formatAperture, formatBytes, formatCaptured, formatFocal, formatShutter, rawExtension } from "../lib/format";
import { t } from "../strings";

interface InspectorProps {
  photo: Photo | undefined;
  onClose: () => void;
}

/** A sheet that slides over the right edge; toggled with I. */
export function Inspector({ photo, onClose }: InspectorProps) {
  if (!photo) return null;
  const exposure = [formatShutter(photo.exposureTime), formatAperture(photo.aperture), photo.iso ? `ISO ${photo.iso}` : null]
    .filter(Boolean)
    .join("   ");
  const raw = rawExtension(photo.rawPath);
  const folder = photo.jpegPath.replace(/[\\/][^\\/]*$/, "");
  const rows: Array<[string, string | null]> = [
    [t.inspector.captured, formatCaptured(photo.capturedAt)],
    [t.inspector.camera, photo.camera],
    [t.inspector.lens, photo.lens],
    [t.inspector.exposure, [exposure, formatFocal(photo.focalLength)].filter(Boolean).join("   ") || null],
    [t.inspector.dimensions, photo.width && photo.height ? `${photo.width} × ${photo.height}` : null],
    [t.inspector.size, formatBytes(photo.fileSize)],
    [t.inspector.folder, folder]
  ];

  return (
    <aside className="inspector" aria-label={t.inspector.title}>
      <header>
        <span className="inspector-name">{photo.fileName}</span>
        <button className="icon-button" onClick={onClose} aria-label={t.dismiss}>
          ×
        </button>
      </header>
      <div className={raw ? "pair-tag is-paired" : "pair-tag"}>
        <span className="pair-dot" />
        {raw ? `JPEG + ${raw}` : t.inspector.noRaw}
      </div>
      <dl>
        {rows
          .filter(([, value]) => value)
          .map(([label, value]) => (
            <div key={label}>
              <dt>{label}</dt>
              <dd className={label === t.inspector.folder ? "" : "mono"} title={value ?? undefined}>
                {value}
              </dd>
            </div>
          ))}
      </dl>
    </aside>
  );
}
