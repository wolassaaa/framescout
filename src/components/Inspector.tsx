import type { Photo } from "../api";
import { formatAperture, formatBytes, formatCaptured, formatFocal, formatShutter, rawExtension } from "../lib/format";
import { t } from "../strings";

interface InspectorProps {
  photo: Photo | undefined;
  index: number;
  count: number;
}

export function Inspector({ photo, index, count }: InspectorProps) {
  if (!photo) return <aside className="inspector" />;
  const exposure = [formatShutter(photo.exposureTime), formatAperture(photo.aperture), photo.iso ? `ISO ${photo.iso}` : null]
    .filter(Boolean)
    .join("  ");
  const raw = rawExtension(photo.rawPath);
  const folder = photo.jpegPath.replace(/[\\/][^\\/]*$/, "");
  const rows: Array<[string, string | null]> = [
    [t.inspector.captured, formatCaptured(photo.capturedAt)],
    [t.inspector.camera, photo.camera],
    [t.inspector.lens, [photo.lens, formatFocal(photo.focalLength)].filter(Boolean).join(" · ") || null],
    [t.inspector.exposure, exposure || null],
    [t.inspector.dimensions, photo.width && photo.height ? `${photo.width} × ${photo.height}` : null],
    [t.inspector.size, formatBytes(photo.fileSize)],
    [t.inspector.folder, folder]
  ];

  return (
    <aside className="inspector">
      <div className="inspector-head">
        <div className="inspector-name">{photo.fileName}</div>
        <div className="inspector-position">
          {index + 1} / {count}
        </div>
      </div>
      <div className={raw ? "raw-pill paired" : "raw-pill"}>{raw ? `${t.inspector.raw} · ${raw}` : t.inspector.noRaw}</div>
      <dl className="meta-list">
        {rows
          .filter(([, value]) => value)
          .map(([label, value]) => (
            <div key={label} className="meta-row">
              <dt>{label}</dt>
              <dd title={value ?? undefined}>{value}</dd>
            </div>
          ))}
      </dl>
    </aside>
  );
}
