/**
 * The open composers of each chat, to fill again from its draft: for words
 * that got there without them, put back by a view that is gone or written in
 * another browser window.
 */

interface OpenComposer {
  refill: () => void
  /** The words it was filled with, or that were written in it since. */
  shows: () => string
}

const composers = new Map<string, Set<OpenComposer>>()

export function onComposerRefill(
  chatId: string,
  refill: () => void,
  shows: () => string,
): () => void {
  const composer = { refill, shows }
  const open = composers.get(chatId) ?? new Set()
  composers.set(chatId, open.add(composer))
  return () => {
    open.delete(composer)
    if (open.size === 0 && composers.get(chatId) === open)
      composers.delete(chatId)
  }
}

/** `unless`: not those that show these words already. */
export function refillComposers(chatId: string, unless?: string): void {
  for (const { refill, shows } of [...(composers.get(chatId) ?? [])])
    if (unless === undefined || shows() !== unless) refill()
}
