/** The first awake chat after these in the list, starting over at its end. */
export function nextAwakeChat(
  order: readonly string[],
  leaving: ReadonlySet<string>,
  isAwake: (id: string) => boolean,
): string | undefined {
  const from = order.findIndex((id) => leaving.has(id)) + 1
  return [...order.slice(from), ...order.slice(0, from)].find(
    (id) => !leaving.has(id) && isAwake(id),
  )
}
