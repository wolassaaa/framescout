import { describe, expect, it } from "vitest";
import type { Marks } from "./marks";
import { saveQueue } from "./saves";

const marks = (flag: -1 | 0 | 1, rating = 0): Marks => ({ flag, rating, color: null });

/** A stand-in for the library: each save waits until the test settles it. */
function library() {
  const sent: Array<{ entries: Array<[string, Marks]>; ok: () => void; fail: (reason: unknown) => void }> = [];
  const send = (entries: Array<[string, Marks]>) =>
    new Promise<void>((ok, fail) => {
      sent.push({ entries, ok, fail });
    });
  return { sent, send };
}

const settled = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("saving marks", () => {
  it("sends one save at a time, in the order the decisions were made", async () => {
    const { sent, send } = library();
    const queue = saveQueue(send);
    void queue.push([["a", marks(1)]], [["a", marks(0)]]);
    void queue.push([["a", marks(-1)]], [["a", marks(1)]]);
    await settled();
    expect(sent.map((save) => save.entries[0][1].flag)).toEqual([1]);

    sent[0].ok();
    await settled();
    expect(sent.map((save) => save.entries[0][1].flag)).toEqual([1, -1]);
  });

  it("failed save restores the last saved marks", async () => {
    const { sent, send } = library();
    const queue = saveQueue(send);
    const first = queue.push([["a", marks(1, 4)]], [["a", marks(0)]]);
    await settled();
    sent[0].ok();
    expect(await first).toBeNull();

    // The screen moved on twice more, but only the first change was stored.
    const second = queue.push([["a", marks(-1, 4)]], [["a", marks(1, 4)]]);
    await settled();
    sent[1].fail("disk full");
    expect(await second).toEqual({ reason: "disk full", restore: [["a", marks(1, 4)]] });
  });

  it("goes back to what the library held, not to what showed before the failed change", async () => {
    const { sent, send } = library();
    const queue = saveQueue(send);
    const first = queue.push([["a", marks(1)]], [["a", marks(0)]]);
    const second = queue.push([["a", marks(-1)]], [["a", marks(1)]]);
    await settled();
    sent[0].fail("locked");
    // A later save for the same photo is waiting: it decides what shows.
    expect(await first).toEqual({ reason: "locked", restore: [] });

    await settled();
    sent[1].fail("locked");
    // Nothing was ever stored, so the photo goes back to how it was loaded:
    // unflagged, although it showed "kept" before this change.
    expect(await second).toEqual({ reason: "locked", restore: [["a", marks(0)]] });
  });

  it("is idle only when every save has ended", async () => {
    const { sent, send } = library();
    const queue = saveQueue(send);
    void queue.push([["a", marks(1)]], [["a", marks(0)]]);
    let idle = false;
    void queue.idle().then(() => {
      idle = true;
    });
    await settled();
    expect(idle).toBe(false);
    sent[0].ok();
    await settled();
    expect(idle).toBe(true);
  });
});
