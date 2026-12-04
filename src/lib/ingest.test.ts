import { describe, expect, it } from "vitest";
import type { Photo } from "../api";
import { copiedShare, mergeArrivals, shootDate } from "./ingest";

const photo = (id: string, flag = 0, rating = 0, color: string | null = null): Photo => ({
  id,
  shootId: "s",
  fileName: `${id}.JPG`,
  jpegPath: `D:/${id}.JPG`,
  rawPath: null,
  fileSize: 1,
  thumbPath: "",
  previewPath: "",
  thumbReady: false,
  flag,
  rating,
  color,
  burst: 0,
  burstSize: 1,
  capturedAt: null,
  camera: null,
  lens: null,
  focalLength: null,
  exposureTime: null,
  aperture: null,
  iso: null,
  width: null,
  height: null,
  orientation: 1,
  score: null
});

describe("shootDate", () => {
  it("takes the day of the first photo", () => {
    expect(shootDate("2026-03-13T14:02:11.25", new Date(2026, 10, 30))).toBe("2026-03-13");
  });

  it("falls back to today in local time", () => {
    expect(shootDate(null, new Date(2026, 0, 5, 23, 59))).toBe("2026-01-05");
    expect(shootDate("not a date", new Date(2026, 11, 24))).toBe("2026-12-24");
  });
});

describe("mergeArrivals", () => {
  it("adds the photos that landed and keeps the marks made meanwhile", () => {
    const shown = [photo("a", -1, 2, "red"), photo("b")];
    // The library has not stored a's reject yet, and burst groups changed.
    const fresh = [{ ...photo("a"), burst: 3 }, photo("b", 1), photo("c")];
    const merged = mergeArrivals(shown, fresh);
    expect(merged.map((item) => [item.id, item.flag, item.rating, item.color, item.burst])).toEqual([
      ["a", -1, 2, "red", 3],
      ["b", 0, 0, null, 0],
      ["c", 0, 0, null, 0]
    ]);
  });
});

describe("copiedShare", () => {
  it("follows bytes, and photos when there are no bytes to count", () => {
    expect(copiedShare(null)).toBe(0);
    expect(copiedShare({ photosDone: 1, photos: 4, bytesDone: 300, bytes: 1200, failed: 0 })).toBe(0.25);
    expect(copiedShare({ photosDone: 2, photos: 4, bytesDone: 0, bytes: 0, failed: 0 })).toBe(0.5);
    expect(copiedShare({ photosDone: 0, photos: 0, bytesDone: 0, bytes: 0, failed: 0 })).toBe(0);
  });
});
