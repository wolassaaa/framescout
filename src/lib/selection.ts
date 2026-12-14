/**
 * The photos a mark goes on: the selected ones that are on show now, else
 * the one under the cursor.
 *
 * A selection is made under one filter and one view; marking photos the
 * person can no longer see is how a P on the best frames turned into an X
 * on all of them after a switch to the frames to drop. So a selected photo
 * counts only while the current filter shows it (`visible`: every frame
 * the grid stands for, the ones stacked behind a cover too, since select
 * all takes those). When none of the selection is on show, the mark goes
 * on the photo under the cursor, as if nothing were selected. In the order
 * the selection was made.
 */
export function markTargets(
  selection: ReadonlySet<string>,
  visible: ReadonlySet<string>,
  cursorId: string | null | undefined
): { ids: string[]; fromSelection: boolean } {
  const chosen = [...selection].filter((id) => visible.has(id));
  if (chosen.length) return { ids: chosen, fromSelection: true };
  return { ids: cursorId ? [cursorId] : [], fromSelection: false };
}

/**
 * How many frames a stack under the cursor stands for when a keep, reject
 * or unflag goes on its cover alone, else null. The grid then shows no sign
 * of it: a rejected cover hands the stack to another frame at once, so
 * the stack looks as before. The person has to be told what was marked.
 */
export function coverOnly(item: { stack: number } | undefined, targets: number, fromSelection: boolean): number | null {
  return item && item.stack > 1 && targets === 1 && !fromSelection ? item.stack : null;
}
