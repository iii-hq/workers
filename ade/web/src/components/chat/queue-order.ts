import type { ReorderTarget } from './ReorderHandle'

/** `order` with `id` put beside the row it was dragged or stepped past. */
export function arrangedAround(
  order: readonly string[],
  id: string,
  target: ReorderTarget,
): string[] {
  const rest = order.filter((other) => other !== id)
  const at =
    'before' in target
      ? rest.indexOf(target.before)
      : rest.indexOf(target.after) + 1
  return [...rest.slice(0, at), id, ...rest.slice(at)]
}

/**
 * The row that `id` now stands before, `null` for the end of the queue, and
 * `undefined` when it has not moved.
 */
export function movedBefore(
  was: readonly string[],
  now: readonly string[],
  id: string,
): string | null | undefined {
  const next = now[now.indexOf(id) + 1] ?? null
  return next === (was[was.indexOf(id) + 1] ?? null) ? undefined : next
}
