import { useEffect, useLayoutEffect, useRef, useState, type PointerEvent } from "react";
import { fileUrl, type Photo } from "../api";
import { zoomOn } from "../lib/burstReview";
import { t } from "../strings";

/** The whole frame, the subject filling the stage, or the camera's own pixels one to one. */
export type PictureMode = "whole" | "subject" | "full";

interface PictureProps {
  photo: Photo;
  previewPath: string | undefined;
  /** Shown until the preview is there. */
  thumbPath: string | undefined;
  mode: PictureMode;
  /** Draw the subject's box and the camera's AF box. */
  showBox: boolean;
  /** An `elementtiming` name for the image, where its first drawing is timed. */
  timing?: string;
}

interface Size {
  width: number;
  height: number;
}

/** The photo's size as it is shown upright, from its EXIF; null when not recorded. */
export function uprightSize(photo: Pick<Photo, "width" | "height" | "orientation">): Size | null {
  if (!photo.width || !photo.height) return null;
  return photo.orientation >= 5 ? { width: photo.height, height: photo.width } : { width: photo.width, height: photo.height };
}

/** Whether the image at `url` has been read and decoded, is still on its way, or will not load. */
export function useDecoded(url: string | null): "ready" | "loading" | "failed" | null {
  const [ended, setEnded] = useState<{ url: string; ok: boolean } | null>(null);
  useEffect(() => {
    if (!url) return;
    let live = true;
    const image = new Image();
    image.src = url;
    image.decode().then(
      () => live && setEnded({ url, ok: true }),
      () => live && setEnded({ url, ok: false })
    );
    return () => {
      live = false;
      image.src = "";
    };
  }, [url]);
  if (!url) return null;
  return ended?.url === url ? (ended.ok ? "ready" : "failed") : "loading";
}

/**
 * One photo on a stage that scrolls when the picture is larger than it.
 * `subject` enlarges the preview until the subject's box fills the stage;
 * `full` loads the photo's own JPEG (read only) and shows it one image pixel
 * to one screen pixel, starting on the subject. Drag to move around.
 */
export function Picture({ photo, previewPath, thumbPath, mode, showBox, timing }: PictureProps) {
  const stage = useRef<HTMLDivElement>(null);
  const [room, setRoom] = useState<Size>({ width: 0, height: 0 });
  /** The preview's own pixel size, once it has loaded. */
  const [preview, setPreview] = useState<(Size & { id: string }) | null>(null);
  const sourceUrl = mode === "full" ? fileUrl(photo.jpegPath) : null;
  const source = useDecoded(sourceUrl);
  const sourceReady = source === "ready";

  useLayoutEffect(() => {
    const element = stage.current;
    if (!element) return;
    const measure = () => setRoom({ width: element.clientWidth, height: element.clientHeight });
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const upright = uprightSize(photo);
  const own = preview?.id === photo.id ? preview : null;
  const shape = own ?? upright;
  const box = photo.subject?.box ?? null;
  const focusBox = photo.score?.focusBox ?? null;

  // The picture fitted into the stage, then enlarged as the mode asks.
  let sheet: Size | null = null;
  let centre: [number, number] = [0.5, 0.5];
  if (shape && room.width > 0 && room.height > 0) {
    const fit = Math.min(room.width / shape.width, room.height / shape.height);
    const fitted = { width: shape.width * fit, height: shape.height * fit };
    let scale = 1;
    if (mode === "subject") {
      // Never past the preview's own pixels: beyond them there is nothing more to see.
      const view = zoomOn(box, room, fitted, (own?.width ?? fitted.width) / fitted.width);
      scale = view.scale;
      centre = view.centre;
    } else if (mode === "full") {
      const pixels = upright?.width ?? own?.width ?? fitted.width;
      scale = pixels / window.devicePixelRatio / fitted.width;
      if (box) centre = [box[0] + box[2] / 2, box[1] + box[3] / 2];
    }
    sheet = { width: Math.round(fitted.width * scale), height: Math.round(fitted.height * scale) };
  }

  // Put the subject (or the middle) in the middle of the stage whenever the
  // picture or its size changes.
  useLayoutEffect(() => {
    const element = stage.current;
    if (!element || !sheet) return;
    element.scrollLeft = centre[0] * sheet.width - room.width / 2;
    element.scrollTop = centre[1] * sheet.height - room.height / 2;
  }, [photo.id, mode, sheet?.width, sheet?.height, room.width, room.height]);

  const drag = useRef<{ x: number; y: number } | null>(null);
  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    drag.current = { x: event.clientX, y: event.clientY };
    event.currentTarget.setPointerCapture(event.pointerId);
  };
  const onPointerMove = (event: PointerEvent<HTMLDivElement>) => {
    const from = drag.current;
    if (!from) return;
    event.currentTarget.scrollLeft -= event.clientX - from.x;
    event.currentTarget.scrollTop -= event.clientY - from.y;
    drag.current = { x: event.clientX, y: event.clientY };
  };
  const onPointerUp = () => {
    drag.current = null;
  };

  const url = sourceReady && sourceUrl ? sourceUrl : previewPath ? fileUrl(previewPath) : thumbPath ? fileUrl(thumbPath) : null;
  const standin = !previewPath;

  return (
    <div
      className={mode === "whole" ? "picture" : "picture is-enlarged"}
      ref={stage}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={onPointerUp}
    >
      {url && (
        <div className="picture-sheet" style={sheet ?? undefined}>
          <img
            key={photo.id}
            className={standin ? "is-standin" : undefined}
            src={url}
            alt={photo.fileName}
            draggable={false}
            {...(timing ? { elementtiming: timing } : {})}
            onLoad={(event) => {
              // The preview's own size is how far `subject` may enlarge it.
              if (!previewPath || sourceReady) return;
              const { naturalWidth, naturalHeight } = event.currentTarget;
              if (naturalWidth > 0) setPreview({ id: photo.id, width: naturalWidth, height: naturalHeight });
            }}
          />
          {showBox && focusBox && sheet && !standin && (
            <div
              className="focus-box"
              title={t.review.focusBox}
              style={{
                left: focusBox[0] * sheet.width,
                top: focusBox[1] * sheet.height,
                width: focusBox[2] * sheet.width,
                height: focusBox[3] * sheet.height
              }}
            />
          )}
          {showBox && box && sheet && !standin && (
            <div
              className="subject-box"
              style={{
                left: box[0] * sheet.width,
                top: box[1] * sheet.height,
                width: box[2] * sheet.width,
                height: box[3] * sheet.height
              }}
            />
          )}
        </div>
      )}
      {source && source !== "ready" && (
        <span className="picture-note mono">{source === "loading" ? t.review.loadingFull : t.review.noFull}</span>
      )}
    </div>
  );
}
