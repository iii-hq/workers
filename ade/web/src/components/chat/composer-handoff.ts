/**
 * The sent message forms out of the composer. The composer notes where its
 * words were as it submits; the chat binds that spot to the user row it
 * appends; the row, on its first layout, starts its bubble there and
 * travels to its place in the thread, the bubble filling in around the
 * words as it lands. A send that queues (it waits at the end of the chat) or
 * lands later than a breath after the submit never claims the spot.
 */

export interface HandoffRect {
  left: number
  top: number
  width: number
  height: number
}

/** A staged spot is claimed within this long of the submit or dropped. */
const HANDOFF_TTL_MS = 1500

let staged: { rect: HandoffRect; at: number } | null = null
const bound = new Map<string, { rect: HandoffRect; at: number }>()

/** The composer: where its words are, just before it clears. */
export function stageComposerHandoff(rect: HandoffRect | null): void {
  staged = rect ? { rect, at: Date.now() } : null
}

/** The chat: the staged spot now belongs to this user row. */
export function bindComposerHandoff(messageId: string): void {
  if (!staged) return
  const fresh = Date.now() - staged.at <= HANDOFF_TTL_MS
  if (fresh) bound.set(messageId, staged)
  staged = null
}

/** Whether a row will form out of the composer (so no second entrance). */
export function hasComposerHandoff(messageId: string): boolean {
  const entry = bound.get(messageId)
  if (!entry) return false
  if (Date.now() - entry.at > HANDOFF_TTL_MS) {
    bound.delete(messageId)
    return false
  }
  return true
}

/** The row: take the spot it starts from, once. */
export function takeComposerHandoff(messageId: string): HandoffRect | null {
  const entry = bound.get(messageId)
  bound.delete(messageId)
  if (!entry || Date.now() - entry.at > HANDOFF_TTL_MS) return null
  return entry.rect
}

/** Test seam. */
export function resetComposerHandoff(): void {
  staged = null
  bound.clear()
}
