import { describe, expect, it } from "vitest";
import type { Photo, Subject } from "../api";
import {
  burstScores,
  burstsOf,
  confirmBurst,
  decided,
  defaultKeep,
  opened,
  ranked,
  reviewAction,
  standing,
  zoomOn,
  type Manual
} from "./burstReview";
import { emptyHistory, record, undo, withMarks } from "./marks";

const subject = (score: number): Subject => ({ category: "car", score, box: null, parts: [] });

const photo = (id: string, patch: Partial<Photo> = {}): Photo => ({
  id,
  shootId: "s",
  fileName: `${id}.JPG`,
  jpegPath: `/p/${id}.JPG`,
  rawPath: null,
  fileSize: 1000,
  thumbPath: "",
  previewPath: "",
  thumbReady: true,
  flag: 0,
  rating: 0,
  color: null,
  burst: 0,
  burstSize: 1,
  capturedAt: null,
  camera: "R5",
  lens: null,
  focalLength: null,
  exposureTime: null,
  aperture: null,
  iso: null,
  width: null,
  height: null,
  orientation: 1,
  score: null,
  subject: null,
  ...patch
});

const sharp = (sharpness: number) => ({ sharpness, whole: 0, verdict: "keep" as const, reasons: [] });

/** Ten frames of one burst, scored 10, 20 … 100 in capture order. */
const ten = () => Array.from({ length: 10 }, (_, index) => photo(`p${index}`, { subject: subject((index + 1) * 10) }));

const flags = (photos: Photo[]) => photos.map((item) => item.flag);

describe("reviewing by burst", () => {
  it("keeps one of up to five frames, two of up to twenty, three of more", () => {
    expect([1, 5, 6, 20, 21].map(defaultKeep)).toEqual([1, 1, 2, 2, 3]);
  });

  it("groups photos by burst, in the order they were taken", () => {
    const photos = [photo("a", { burst: 0 }), photo("b", { burst: 1 }), photo("c", { burst: 1 }), photo("d", { burst: 2 })];
    expect(burstsOf(photos).map((burst) => burst.map((item) => item.id))).toEqual([["a"], ["b", "c"], ["d"]]);
  });

  it("orders a burst by score, best first, and by capture order where scores are equal", () => {
    const burst = [photo("a", { subject: subject(40) }), photo("b", { subject: subject(90) }), photo("c", { subject: subject(40) })];
    expect(ranked(burst, burstScores(burst)).map((item) => item.id)).toEqual(["b", "a", "c"]);
  });

  it("burst order falls back to peak", () => {
    // One frame the detector has not seen: the whole burst goes by sharpness,
    // the one look every frame has had.
    const burst = [
      photo("a", { score: sharp(300), subject: subject(95) }),
      photo("b", { score: sharp(900), subject: subject(20) }),
      photo("c", { score: sharp(600) })
    ];
    expect(ranked(burst, burstScores(burst)).map((item) => item.id)).toEqual(["b", "c", "a"]);
    // A frame not measured at all goes last.
    const unmeasured = [photo("a"), photo("b", { score: sharp(5) })];
    expect(ranked(unmeasured, burstScores(unmeasured)).map((item) => item.id)).toEqual(["b", "a"]);
  });

  it("confirming ten frames with two kept gives two keeps and eight rejects", () => {
    const burst = ten();
    const order = ranked(burst, burstScores(burst));
    const changes = confirmBurst(order, 2, new Map());
    const after = withMarks(burst, new Map(changes.map((change) => [change.id, change.after])));
    expect(after.filter((item) => item.flag === 1).map((item) => item.id)).toEqual(["p8", "p9"]);
    expect(flags(after).filter((flag) => flag === -1)).toHaveLength(8);
  });

  it("a frame kept by hand stays kept on top of the preselected ones", () => {
    const burst = ten();
    const order = ranked(burst, burstScores(burst));
    // The ninth in rank, kept by hand; and one of the top two turned down.
    const changes = confirmBurst(order, 2, new Map([[order[8].id, "keep"]]));
    const after = withMarks(burst, new Map(changes.map((change) => [change.id, change.after])));
    expect(flags(after).filter((flag) => flag === 1)).toHaveLength(3);
    expect(flags(after).filter((flag) => flag === -1)).toHaveLength(7);
    const turnedDown = confirmBurst(order, 2, new Map([[order[0].id, "reject"]]));
    expect(turnedDown.find((change) => change.id === order[0].id)?.after.flag).toBe(-1);
  });

  it("leaves stars and colours alone, and photos already as decided out of the change", () => {
    const burst = [photo("a", { subject: subject(90), flag: 1, rating: 4 }), photo("b", { subject: subject(10), color: "red" })];
    const changes = confirmBurst(ranked(burst, burstScores(burst)), 1, new Map());
    expect(changes).toEqual([
      { id: "b", before: { flag: 0, rating: 0, color: "red" }, after: { flag: -1, rating: 0, color: "red" } }
    ]);
  });

  it("one undo takes a confirmed burst back to how it was", () => {
    const burst = ten();
    burst[3] = { ...burst[3], flag: 1 };
    const changes = confirmBurst(ranked(burst, burstScores(burst)), 2, new Map());
    const confirmed = withMarks(burst, new Map(changes.map((change) => [change.id, change.after])));
    expect(decided(confirmed)).toBe(true);

    const back = undo(record(emptyHistory(), changes))!;
    const restored = withMarks(confirmed, new Map(back.restore));

    expect(flags(restored)).toEqual(flags(burst));
    expect(decided(restored)).toBe(false);
  });

  it("a frame marked earlier counts as decided by hand for as long as it carries the mark", () => {
    const burst = ten();
    burst[0] = { ...burst[0], flag: 1 };
    burst[9] = { ...burst[9], flag: -1 };
    const none = new Map<string, Manual | null>();

    expect([...standing(burst, none)]).toEqual([
      ["p0", "keep"],
      ["p9", "reject"]
    ]);
    // The mark is taken back (undo): the frame follows the preselection again.
    burst[0] = { ...burst[0], flag: 0 };
    expect([...standing(burst, none)]).toEqual([["p9", "reject"]]);
  });

  it("what is decided in this review goes before the mark a frame carries, and can free it", () => {
    const burst = ten();
    burst[0] = { ...burst[0], flag: 1 };
    burst[1] = { ...burst[1], flag: 1 };
    const touched = new Map<string, Manual | null>([
      ["p0", "reject"],
      ["p1", null],
      ["p5", "keep"]
    ]);

    expect([...standing(burst, touched)].sort()).toEqual([
      ["p0", "reject"],
      ["p5", "keep"]
    ]);
  });

  it("the order of a burst is settled when it is opened and stays while scores arrive", () => {
    const burst = [
      photo("a", { score: sharp(900) }),
      photo("b", { score: sharp(500), subject: subject(80) }),
      photo("c", { score: sharp(100), subject: subject(95) })
    ];
    const review = opened(burst);
    expect([review.scored, review.order, review.keep]).toEqual([false, ["a", "b", "c"], 1]);

    // The detector reaches the last frame: the same burst is not opened afresh.
    // Now ranked by score and sharpness together: "a" is unusable (10), and
    // "b" (80, sharper) passes "c" (95, an eighth of the sharpest or less).
    const later = burst.map((item) => (item.id === "a" ? { ...item, subject: subject(10) } : item));
    expect(opened(later).key).toBe(review.key);
    expect(opened(later).order).toEqual(["b", "c", "a"]);
    // Another burst, or this one with a frame more, is.
    expect(opened(later.slice(1)).key).not.toBe(review.key);
    expect(opened([]).order).toEqual([]);
  });

  it("holding Enter down confirms one burst, not the ones after it", () => {
    const enter = { key: "Enter", ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, repeat: false };

    expect(reviewAction(enter, true)).toBe("confirm");
    expect(reviewAction({ ...enter, repeat: true }, true)).toBe(null);
    // Arrows may repeat.
    expect(reviewAction({ ...enter, key: "ArrowRight", repeat: true }, true)).toBe("forward");
  });

  it("no key reaches the review while a dialog is in front of it", () => {
    const base = { ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, repeat: false };

    for (const key of ["Enter", "Tab", "p", "x", "[", "]", "u", "Escape"]) {
      expect(reviewAction({ ...base, key }, false)).toBe(null);
    }
    expect(reviewAction({ ...base, key: "z", ctrlKey: true }, false)).toBe(null);
    expect(reviewAction({ ...base, key: "z", ctrlKey: true }, true)).toBe("undo");
    expect(reviewAction({ ...base, key: "Tab", shiftKey: true }, true)).toBe("previous");
    expect(reviewAction({ ...base, key: "P" }, true)).toBe("keep");
    expect(reviewAction({ ...base, key: "p", altKey: true }, true)).toBe(null);
  });

  it("zooms on the subject with room around it, never past the picture's own pixels", () => {
    // A box a quarter of the frame wide in a 1000-wide stage showing the picture 1000 wide.
    const view = zoomOn([0.25, 0.25, 0.25, 0.25], { width: 1000, height: 600 }, { width: 1000, height: 600 }, 4);
    // 1.5 times the box must fit: 1000 / (0.25 × 1.5 × 1000) = 2.67.
    expect(view.scale).toBeCloseTo(2.667, 2);
    expect(view.centre).toEqual([0.375, 0.375]);
    // A tiny box would need more than the picture has.
    expect(zoomOn([0.5, 0.5, 0.01, 0.01], { width: 1000, height: 600 }, { width: 1000, height: 600 }, 2.56).scale).toBe(2.56);
    // No box: the whole frame, centred.
    expect(zoomOn(null, { width: 1000, height: 600 }, { width: 1000, height: 600 }, 4)).toEqual({ scale: 1, centre: [0.5, 0.5] });
  });
});
