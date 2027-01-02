/**
 * From T3 Code (apps/web/src/threadSelectionStore.ts at 9381ea58682).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: plain functions over a value the list holds, no store.
 */

/** Several chats picked in the list, to do one thing with all of them. */
export interface ChatSelection {
  readonly ids: ReadonlySet<string>
  /** Where a range starts. */
  readonly anchor: string | null
  /** What the last range from there added, so the next one can replace it. */
  readonly range: ReadonlySet<string>
}

const NONE: ReadonlySet<string> = new Set()
export const NO_SELECTION: ChatSelection = {
  ids: NONE,
  anchor: null,
  range: NONE,
}

/** The open chat looks selected, so a new selection starts from it. */
export function toggleSelected(
  { ids, anchor, range }: ChatSelection,
  id: string,
  open: string | null,
): ChatSelection {
  const next = new Set(ids)
  if (next.size === 0 && open !== null && open !== id) next.add(open).add(id)
  else if (!next.delete(id)) next.add(id)
  const kept = anchor === id ? null : anchor
  const from = next.has(id) ? id : kept
  return { ids: next, anchor: from, range: from === anchor ? range : NONE }
}

/** Everything from where the selection started to `id`, as the list stands. */
export function selectTo(
  selection: ChatSelection,
  id: string,
  order: readonly string[],
  open: string | null,
): ChatSelection {
  const anchor = selection.ids.size === 0 ? open : selection.anchor
  const next = new Set(selection.ids)
  for (const old of selection.range) next.delete(old)
  const from = anchor === null ? -1 : order.indexOf(anchor)
  const to = order.indexOf(id)
  if (from === -1 || to === -1)
    return { ids: next.add(id), anchor: id, range: NONE }
  const added = order
    .slice(Math.min(from, to), Math.max(from, to) + 1)
    .filter((other) => !next.has(other))
  return {
    ids: new Set([...next, ...added]),
    anchor,
    range: new Set(added),
  }
}
