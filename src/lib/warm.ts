/**
 * Keeps the frames around the cursor loaded and decoded.
 *
 * Fetching a preview ahead of time is not enough: an image nobody refers to is
 * dropped again, and the next flip pays for reading and decoding it (about
 * 45 ms for a 2560 px preview). Holding the image and asking for its pixels
 * keeps both ready, so showing it takes one frame.
 */
export interface WarmImage {
  src: string;
  decode(): Promise<void>;
}

export interface WarmFrames {
  /** Holds these frames, most wanted first, and starts on the ones that are new. */
  hold(urls: string[]): void;
  /** What is held now, most recently wanted first. */
  held(): string[];
}

/**
 * `limit` is how many frames stay held once they are no longer asked for;
 * frames that are asked for are always held, however many there are.
 */
export function warmFrames(limit: number, make: () => WarmImage = () => new Image()): WarmFrames {
  /** Insertion order is age: the first entry is the one wanted longest ago. */
  const images = new Map<string, WarmImage>();

  return {
    hold(urls) {
      const wanted = [...new Set(urls)];
      // Start on the most wanted frame first.
      const ready = wanted.map((url): [string, WarmImage] => {
        const known = images.get(url);
        if (known) return [url, known];
        const image = make();
        image.src = url;
        // A frame that will not decode is reported where it is shown, not here.
        image.decode().catch(() => undefined);
        return [url, image];
      });
      // Re-insert least wanted first, so the most wanted ends up newest.
      for (const [url, image] of ready.reverse()) {
        images.delete(url);
        images.set(url, image);
      }
      const keep = Math.max(limit, wanted.length);
      for (const [url, image] of images) {
        if (images.size <= keep) break;
        images.delete(url);
        image.src = "";
      }
    },
    held: () => [...images.keys()].reverse()
  };
}
