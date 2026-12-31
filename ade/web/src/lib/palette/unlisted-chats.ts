/**
 * Search hits the sidebar has not loaded.
 *
 * `session::search` reads every chat, however old, while the sidebar holds
 * only the pages it has read. A hit outside them opens like any other (the
 * chat view reads a session it does not hold by its id), so all that is left
 * to decide is whether it is a chat of its own: a side chat, and whatever was
 * spawned inside one, shows in its conversation's side panel until it is kept
 * (`hideSideChats` keeps the same rule for the chats the sidebar holds).
 */

import { SIDE_CHAT_KEEP_KEY, SIDE_CHAT_KEY } from '@/lib/chat-aside'
import type { SessionSearchHit } from '@/lib/sessions/api'
import type { SearchableChat } from './chat-search'
import type { KeptRead } from './kept-reads'

/** The most parents read above one hit; `session::search` walks as many. */
const MAX_PARENT_READS = 8
/** How long the rows wait for another of those reads to be answered: one that
 *  hangs costs its own row, not everyone's. */
const READS_WAIT_MS = 2_000

export interface HeldChats {
  /** The chats search may show, by id. */
  shown: ReadonlyMap<string, SearchableChat>
  /** Every chat this client holds, a hidden side chat included. */
  ids: ReadonlySet<string>
}

/** A conversation nothing spawned: the hit alone says so, no read needed. A
 *  session-manager that sends no `root_session_id` leaves it open. */
function isConversation(hit: SessionSearchHit): boolean {
  return (
    hit.root_session_id === hit.session_id &&
    !hit.relation &&
    !hit.parent_session_id
  )
}

async function belongsInSearch(
  sessionId: string,
  held: HeldChats,
  read: KeptRead,
  over: () => boolean,
): Promise<boolean> {
  const seen = new Set<string>()
  let id: unknown = sessionId
  while (typeof id === 'string' && id !== '' && !seen.has(id)) {
    if (held.shown.has(id)) return true
    if (held.ids.has(id)) return false
    // What is above may keep it out: nobody knows, as when a read fails.
    if (seen.size > MAX_PARENT_READS) throw new Error('too many parents')
    seen.add(id)
    const meta = await read(id, over)
    // The hit itself is gone; a missing parent only ends the walk.
    if (!meta) return id !== sessionId
    const { metadata } = meta
    if (metadata?.[SIDE_CHAT_KEY] && metadata[SIDE_CHAT_KEEP_KEY] !== true)
      return false
    id = metadata?.parent_session_id
  }
  return true
}

/**
 * `held.shown` with the hits it lacks added, less the ones that are no chat
 * of their own. A hit that cannot be read in time, or lies too deep, is left
 * out, since it may be one of those, and counts as `unread`, since it may not;
 * the others stay.
 * `onKnown` gets the rows that need no read, before the first one starts.
 */
export async function withUnlistedChats(
  hits: readonly SessionSearchHit[],
  held: HeldChats,
  read: KeptRead,
  {
    signal,
    onKnown,
  }: {
    signal?: AbortSignal
    onKnown?: (chats: ReadonlyMap<string, SearchableChat>) => void
  } = {},
): Promise<{ chats: ReadonlyMap<string, SearchableChat>; unread: number }> {
  const unlisted = hits.filter((hit) => !held.ids.has(hit.session_id))
  if (unlisted.length === 0) return { chats: held.shown, unread: 0 }
  const known = new Map(held.shown)
  const add = (chats: Map<string, SearchableChat>, hit: SessionSearchHit) =>
    chats.set(hit.session_id, {
      id: hit.session_id,
      title: hit.title,
      updatedAt: hit.updated_at,
    })
  for (const hit of unlisted) if (isConversation(hit)) add(known, hit)
  const doubtful = unlisted.filter((hit) => !isConversation(hit))
  if (doubtful.length === 0) return { chats: known, unread: 0 }
  onKnown?.(known)
  let timedOut = false
  const over = () => timedOut || signal?.aborted === true
  let late: ReturnType<typeof setTimeout> | undefined
  let giveUp = () => {}
  const tooLate = new Promise<never>((_, reject) => {
    giveUp = () => {
      timedOut = true
      reject(new Error(`no answer for ${READS_WAIT_MS} ms`))
    }
  })
  const wait = () => {
    clearTimeout(late)
    late = setTimeout(giveUp, READS_WAIT_MS)
  }
  wait()
  // Only a few run at once, so many of them may take longer than one wait.
  const reading: KeptRead = async (sessionId, isOver) => {
    const meta = await read(sessionId, isOver)
    if (!timedOut) wait()
    return meta
  }
  let unread = 0
  const shown = await Promise.all(
    doubtful.map((hit) =>
      Promise.race([
        belongsInSearch(hit.session_id, held, reading, over),
        tooLate,
      ]).catch((err) => {
        // Nobody waits for the answer to a query that was typed past.
        if (!signal?.aborted)
          console.warn(`[palette] could not read ${hit.session_id}`, err)
        unread += 1
        return false
      }),
    ),
  )
  clearTimeout(late)
  const chats = new Map(known)
  doubtful.forEach((hit, index) => {
    if (shown[index]) add(chats, hit)
  })
  return { chats, unread }
}
