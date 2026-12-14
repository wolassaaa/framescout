import { describe, expect, it } from "vitest";
import type { Photo, Subject } from "../api";
import {
  burstHolding,
  burstScores,
  burstsOf,
  confirmBurst,
  decided,
  defaultKeep,
  enterAction,
  moveLine,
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

  it("a frame given stars or a colour counts as kept by hand: confirming never rejects it", () => {
    // Twelve frames keep two; the ninth in rank carries five stars, set in the grid.
    const burst = Array.from({ length: 12 }, (_, index) => photo(`p${index}`, { subject: subject(99 - index) }));
    burst[8] = { ...burst[8], rating: 5 };
    const review = opened(burst);
    const order = ranked(burst, burstScores(burst));
    expect(review.keep).toBe(2);
    expect(order[8].id).toBe("p8");

    // B, then Enter: the review confirms with what stands by hand.
    const changes = confirmBurst(order, review.keep, standing(burst));
    const after = withMarks(burst, new Map(changes.map((change) => [change.id, change.after])));
    expect(after.find((item) => item.id === "p8")?.flag).toBe(1);
    expect(after.find((item) => item.id === "p8")?.rating).toBe(5);
    expect(flags(after).filter((flag) => flag === 1)).toHaveLength(3);
    expect(flags(after).filter((flag) => flag === -1)).toHaveLength(9);

    // A colour label alone counts the same; a frame freed in this review follows the preselection.
    const labelled = burst.map((item) => (item.id === "p8" ? { ...item, rating: 0, color: "red" } : item));
    expect(standing(labelled).get("p8")).toBe("keep");
    expect(standing(burst, new Map([["p8", null]])).has("p8")).toBe(false);
    expect(standing(burst, new Map([["p8", "reject"]])).get("p8")).toBe("reject");
    // A frame rejected by hand stays rejected, stars or not.
    expect(standing([{ ...burst[8], flag: -1 }]).get("p8")).toBe("reject");
  });

  it("moving the line over a frame with stars leaves it kept: ] then [ never rejects it", () => {
    // Twelve frames keep two; `starred` frame (by rank, as the ids go) carries five stars.
    const burstWith = (starred: string) =>
      Array.from({ length: 12 }, (_, index) =>
        photo(`p${index}`, { subject: subject(99 - index), rating: `p${index}` === starred ? 5 : 0 })
      );
    /** Presses ] and [ from `keep`, then confirms: each frame's flag after, by id. */
    const after = (burst: Photo[], keys: string, keep = 2, touched = new Map<string, Manual | null>()) => {
      const order = ranked(burst, burstScores(burst));
      let at = { keep, touched };
      for (const key of keys) at = moveLine(order, at.keep, at.touched, key === "]" ? 1 : -1) ?? at;
      const changes = confirmBurst(order, at.keep, standing(burst, at.touched));
      const marked = withMarks(burst, new Map(changes.map((change) => [change.id, change.after])));
      return { ...at, flags: new Map(marked.map((item) => [item.id, item.flag])) };
    };

    // The first frame past the line carries the stars: ] seems to change
    // nothing, as it is kept already, and the [ after it must not let it go.
    const next = after(burstWith("p2"), "][");
    expect(next.keep).toBe(2);
    expect(standing(burstWith("p2"), next.touched).get("p2")).toBe("keep");
    expect(next.flags.get("p2")).toBe(1);

    // The ninth in rank: ] seven times takes the line past it, [ once brings it back.
    const ninth = after(burstWith("p8"), "]]]]]]][");
    expect(ninth.keep).toBe(8);
    expect(ninth.flags.get("p8")).toBe(1);
    // Without stars that frame would go.
    expect(next.flags.get("p8")).toBe(-1);

    // A frame decided in this review still follows the line that crosses it: X'd, then taken in by ].
    const crossedOut = after(burstWith("p8"), "]", 2, new Map([["p2", "reject"]]));
    expect(crossedOut.touched.get("p2")).toBe(null);
    expect(crossedOut.flags.get("p2")).toBe(1);
    // U on the starred frame is a decision too: after it, the line lets it go.
    expect(after(burstWith("p8"), "[", 9, new Map([["p8", null]])).flags.get("p8")).toBe(-1);
    // At either end the line does not move.
    const order = ranked(burstWith("p8"), burstScores(burstWith("p8")));
    expect(moveLine(order, 0, new Map(), -1)).toBe(null);
    expect(moveLine(order, order.length, new Map(), 1)).toBe(null);
  });

  it("the first Enter on a burst blurred throughout warns; a second one confirms", () => {
    const blurred = (id: string) => photo(id, { subject: { ...subject(90), sharp: 0.2 } });
    const burst = [blurred("a"), blurred("b"), blurred("c")];
    expect(opened(burst).keep).toBe(0);

    expect(enterAction(burst, 0, false)).toBe("warn");
    expect(enterAction(burst, 0, true)).toBe("confirm");
    // ] or P first keeps a frame: the burst is not rejected whole, Enter confirms at once.
    expect(enterAction(burst, 1, false)).toBe("confirm");
    // A burst with a sharp frame, and a single frame on show alone, confirm as before.
    expect(enterAction([blurred("a"), photo("d", { subject: { ...subject(90), sharp: 0.8 } })], 1, false)).toBe("confirm");
    expect(enterAction([blurred("a")], 0, false)).toBe("confirm");
    // Nothing kept on screen warns whatever the ranking says now: a burst opened
    // blurred whose readings later improve, or one taken down to nothing with [.
    expect(enterAction([blurred("a"), photo("d", { subject: { ...subject(90), sharp: 0.8 } })], 0, false)).toBe("warn");
    // A held-down Enter never reaches it: only a fresh press is a second Enter.
    const enter = { key: "Enter", ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, repeat: true };
    expect(reviewAction(enter, true)).toBe(null);
  });

  it("after an undo the review goes back to the burst the undo took back", () => {
    const photos = [photo("a", { burst: 0 }), photo("b", { burst: 0 }), photo("c", { burst: 1 }), photo("d", { burst: 2 })];
    const bursts = burstsOf(photos);
    // Enter on the second burst moved the review on to the third; Ctrl+Z restores "c".
    const confirmed = confirmBurst(bursts[1], 1, new Map());
    const back = undo(record(emptyHistory(), confirmed))!;
    expect(burstHolding(bursts, back.ids)).toBe(1);
    expect(burstHolding(bursts, ["b", "d"])).toBe(0);
    expect(burstHolding(bursts, [])).toBe(-1);
    expect(burstHolding(bursts, ["elsewhere"])).toBe(-1);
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
