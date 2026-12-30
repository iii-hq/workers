/**
 * The chat each tab was opened from, for the preview cards, which know only
 * their tab's id. Start events tell it at once; every read of the tab list
 * tells it for the tabs that were open before this console was.
 */

let chats: ReadonlyMap<string, string> = new Map()
const listeners = new Set<() => void>()

/** What a start event or the list says of some tabs. A tab's chat never
 * changes, so a slow read can't undo what is known of another tab. */
export function noteTabChats(
  tabs: readonly { session_id: string; conversation_id?: string }[],
): void {
  const next = new Map(chats)
  for (const { session_id, conversation_id } of tabs) {
    if (conversation_id) next.set(session_id, conversation_id)
    else next.delete(session_id)
  }
  set(next)
}

export function forgetTabChat(sessionId: string): void {
  const next = new Map(chats)
  next.delete(sessionId)
  set(next)
}

function set(next: ReadonlyMap<string, string>) {
  if (next.size === chats.size && [...next].every(([id, chat]) => chats.get(id) === chat)) return
  chats = next
  for (const listener of [...listeners]) listener()
}

export function subscribeTabChats(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function tabChats(): ReadonlyMap<string, string> {
  return chats
}
