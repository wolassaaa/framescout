import { describe, expect, it } from "vitest";
import { warmFrames, type WarmImage } from "./warm";

/** Stands in for `new Image()`: records what was asked of it. */
function fakeImages(decode: () => Promise<void> = () => Promise.resolve()) {
  const made: Array<WarmImage & { decodes: number }> = [];
  const make = () => {
    const image = {
      src: "",
      decodes: 0,
      decode() {
        image.decodes += 1;
        return decode();
      }
    };
    made.push(image);
    return image;
  };
  return { made, make };
}

describe("warmFrames", () => {
  it("loads and decodes each frame it is asked to hold", () => {
    const { made, make } = fakeImages();
    const warm = warmFrames(4, make);
    warm.hold(["a.jpg", "b.jpg"]);
    expect(made.map((image) => image.src)).toEqual(["a.jpg", "b.jpg"]);
    expect(made.map((image) => image.decodes)).toEqual([1, 1]);
    expect(warm.held()).toEqual(["a.jpg", "b.jpg"]);
  });

  it("does not load a frame again while it is held", () => {
    const { made, make } = fakeImages();
    const warm = warmFrames(4, make);
    warm.hold(["a.jpg", "b.jpg"]);
    warm.hold(["b.jpg", "c.jpg"]);
    expect(made.map((image) => image.src)).toEqual(["a.jpg", "b.jpg", "c.jpg"]);
    expect(made.map((image) => image.decodes)).toEqual([1, 1, 1]);
  });

  it("keeps recent frames up to the limit, so one step back is still warm", () => {
    const { make } = fakeImages();
    const warm = warmFrames(3, make);
    warm.hold(["a.jpg", "b.jpg"]);
    warm.hold(["c.jpg"]);
    // Of the two it no longer asks for, the one that was wanted more is kept longer.
    expect(warm.held()).toEqual(["c.jpg", "a.jpg", "b.jpg"]);
    warm.hold(["d.jpg", "c.jpg"]);
    expect(warm.held()).toEqual(["d.jpg", "c.jpg", "a.jpg"]);
  });

  it("lets go of the oldest frames first and never of a wanted one", () => {
    const { made, make } = fakeImages();
    const warm = warmFrames(2, make);
    warm.hold(["a.jpg", "b.jpg"]);
    warm.hold(["c.jpg", "d.jpg", "e.jpg"]);
    expect(warm.held()).toEqual(["c.jpg", "d.jpg", "e.jpg"]);
    // A released image stops loading.
    expect(made.filter((image) => image.src === "").length).toBe(2);
  });

  it("treats a frame that cannot be decoded as held, without an unhandled failure", async () => {
    const { make } = fakeImages(() => Promise.reject(new Error("broken image")));
    const warm = warmFrames(4, make);
    warm.hold(["bad.jpg"]);
    await Promise.resolve();
    expect(warm.held()).toEqual(["bad.jpg"]);
  });

  it("ignores repeats in one request", () => {
    const { made, make } = fakeImages();
    const warm = warmFrames(4, make);
    warm.hold(["a.jpg", "a.jpg"]);
    expect(made).toHaveLength(1);
  });
});
