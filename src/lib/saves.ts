import type { Marks } from "./marks";

type Entries = Array<[string, Marks]>;

/** A save that did not go through, and what to show for its photos again. */
export interface FailedSave {
  reason: unknown;
  /**
   * The marks the library holds for the photos of the failed save. A photo
   * with a later save waiting is left out: that save decides what it shows.
   */
  restore: Entries;
}

export interface SaveQueue {
  /**
   * Sends `entries` once every save before it has ended. `before` is what the
   * photos showed before this change. Resolves to `null` when stored.
   */
  push(entries: Entries, before: Entries): Promise<FailedSave | null>;
  /** Resolves when every save queued so far has ended. */
  idle(): Promise<void>;
}

/**
 * Stores marks one save at a time, in the order the decisions were made, so
 * the library ends up with the last decision however long each save takes.
 * It also remembers what the library holds: after a failed save the photo
 * goes back to that, not to whatever it showed before the failed change.
 */
export function saveQueue(send: (entries: Entries) => Promise<void>): SaveQueue {
  const held = new Map<string, Marks>();
  const latest = new Map<string, number>();
  let sequence = 0;
  let tail: Promise<unknown> = Promise.resolve();
  return {
    push(entries, before) {
      const mine = ++sequence;
      for (const [id] of entries) latest.set(id, mine);
      // The first time a photo is saved, what it showed is what the library held.
      for (const [id, marks] of before) if (!held.has(id)) held.set(id, marks);
      const result = tail
        .then(() => send(entries))
        .then(
          (): FailedSave | null => {
            for (const [id, marks] of entries) held.set(id, marks);
            return null;
          },
          (reason): FailedSave => ({
            reason,
            restore: entries.flatMap(([id]): Entries => {
              const marks = held.get(id);
              return latest.get(id) === mine && marks ? [[id, marks]] : [];
            })
          })
        );
      tail = result;
      return result;
    },
    idle: () => tail.then(() => undefined)
  };
}
