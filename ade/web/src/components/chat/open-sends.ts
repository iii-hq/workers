/**
 * Messages handed to the harness behind a running turn whose send has not
 * answered yet, by chat. A Stop names them, so the harness holds them when
 * they arrive.
 *
 * Kept per chat, not per view: with the chat open twice, the Stop can come
 * from the view that did not send.
 */
const open = new Map<string, Set<string>>()

/** Call the result once the send has answered. */
export function beginSend(conversationId: string, id: string): () => void {
  const ids = open.get(conversationId) ?? new Set<string>()
  open.set(conversationId, ids.add(id))
  return () => {
    ids.delete(id)
    if (ids.size === 0 && open.get(conversationId) === ids) {
      open.delete(conversationId)
    }
  }
}

export function openSends(conversationId: string): string[] {
  return [...(open.get(conversationId) ?? [])]
}
