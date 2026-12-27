/**
 * The chats in the order the person sees them in the sidebar, for keys and
 * actions that go from one chat to another without the mouse.
 *
 * The sidebar owns the order: sorting, sections, pins, and what is folded.
 * It is read at the moment somebody asks, never kept: a list that moved since
 * would lead to another chat than the one below.
 */
export type ChatOrder = readonly string[]
type ReadOrder = () => ChatOrder

/** One for each list on screen: two chat panes side by side have two. */
let lists: readonly ReadOrder[] = []

/**
 * For the sidebar, while it is there. `read` has the chats a person goes
 * through, as they are on screen: no sub-agent's row, nothing archived or
 * otherwise put away, and nothing that is folded.
 */
export function registerChatOrder(read: ReadOrder): () => void {
  const list = () => read()
  lists = [...lists, list]
  return () => {
    lists = lists.filter((other) => other !== list)
  }
}

/** From top to bottom, of the list that came last; null while none is there
    to go by. */
export function chatOrder(): ChatOrder | null {
  return lists.at(-1)?.() ?? null
}

export interface BesideOptions {
  /** Go on at the other end of the list. */
  wrap?: boolean
  /** Chats to pass over, such as those that leave together. */
  skip?: (id: string) => boolean
  /** An order that was read before the chat left the list. */
  order?: ChatOrder | null
}

/** The chat below (`1`) or above (`-1`); null when there is none, and for a
    chat that isn't in the list. */
export function chatBeside(
  id: string,
  step: 1 | -1,
  { wrap = false, skip, order = chatOrder() }: BesideOptions = {},
): string | null {
  const ids = order ?? []
  const at = ids.indexOf(id)
  if (at === -1) return null
  const after = step === 1 ? ids.slice(at + 1) : ids.slice(0, at).reverse()
  const before = step === 1 ? ids.slice(0, at) : ids.slice(at + 1).reverse()
  const ahead = wrap ? [...after, ...before] : after
  return ahead.find((other) => !skip?.(other)) ?? null
}
