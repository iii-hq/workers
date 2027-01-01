/**
 * The chat each tab was opened from, for the preview cards, which know only
 * their tab's id. Start events tell it at once; every read of the tab list
 * tells it for the tabs that were open before this console was.
 */

let chats: ReadonlyMap<string, string> = new Map()
/** When a start or stop event last spoke of a tab, counted. */
const told = new Map<string, number>()
let events = 0
const listeners = new Set<() => void>()

/** What a start event says of some tabs. */
export function noteTabChats(
  tabs: readonly { session_id: string; conversation_id?: string }[],
): void {
  const next = new Map(chats)
  for (const { session_id, conversation_id } of tabs) {
    told.set(session_id, ++events)
    if (conversation_id) next.set(session_id, conversation_id)
    else next.delete(session_id)
  }
  set(next)
}

export function forgetTabChat(sessionId: string): void {
  told.set(sessionId, ++events)
  const next = new Map(chats)
  next.delete(sessionId)
  set(next)
}

/** A read of the whole tab list begins; hand its answer to what this returns.
 * A tab it leaves out is gone, unless an event spoke of it meanwhile: that is
 * newer than the list. */
export function tabListRead(): (
  tabs: readonly { session_id: string; conversation_id?: string }[],
) => void {
  const begun = events
  const newer = (id: string) => (told.get(id) ?? 0) > begun
  return (tabs) => {
    const next = new Map([...chats].filter(([id]) => newer(id)))
    for (const { session_id, conversation_id } of tabs) {
      if (conversation_id && !newer(session_id)) next.set(session_id, conversation_id)
    }
    for (const id of told.keys()) if (!newer(id) && !next.has(id)) told.delete(id)
    set(next)
  }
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
