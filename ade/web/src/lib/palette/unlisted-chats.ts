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
import type { SessionMeta } from '@/lib/sessions/types'
import type { SearchableChat } from './chat-search'

/** The most parents read above one hit; `session::search` walks as many. */
const MAX_PARENT_READS = 8
/** How long the rows wait for those reads: one that hangs costs its own row,
 *  not everyone's. */
const READS_WAIT_MS = 2_000

export type ReadSession = (sessionId: string) => Promise<SessionMeta | null>

export interface HeldChats {
  /** The chats search may show, by id. */
  shown: ReadonlyMap<string, SearchableChat>
  /** Every chat this client holds, a hidden side chat included. */
  ids: ReadonlySet<string>
}

/** One read per session, however many hits share a parent. */
function readOnce(read: ReadSession): ReadSession {
  const reads = new Map<string, Promise<SessionMeta | null>>()
  return (sessionId) => {
    const pending = reads.get(sessionId) ?? read(sessionId)
    reads.set(sessionId, pending)
    return pending
  }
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
  read: ReadSession,
): Promise<boolean> {
  const seen = new Set<string>()
  let id: unknown = sessionId
  while (typeof id === 'string' && id !== '' && !seen.has(id)) {
    if (held.shown.has(id)) return true
    if (held.ids.has(id)) return false
    if (seen.size > MAX_PARENT_READS) return true
    seen.add(id)
    const meta = await read(id)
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
 * of their own. A hit that cannot be read in time is left out, since it may be
 * one of those, and counts as `unread`, since it may not; the others stay.
 */
export async function withUnlistedChats(
  hits: readonly SessionSearchHit[],
  held: HeldChats,
  read: ReadSession,
  signal?: AbortSignal,
): Promise<{ chats: ReadonlyMap<string, SearchableChat>; unread: number }> {
  const unlisted = hits.filter((hit) => !held.ids.has(hit.session_id))
  if (unlisted.length === 0) return { chats: held.shown, unread: 0 }
  const once = readOnce(read)
  let late: ReturnType<typeof setTimeout> | undefined
  const tooLate = new Promise<never>((_, reject) => {
    late = setTimeout(
      () => reject(new Error(`no answer after ${READS_WAIT_MS} ms`)),
      READS_WAIT_MS,
    )
  })
  let unread = 0
  const shown = await Promise.all(
    unlisted.map(
      (hit) =>
        isConversation(hit) ||
        Promise.race([
          belongsInSearch(hit.session_id, held, once),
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
  const chats = new Map(held.shown)
  unlisted.forEach((hit, index) => {
    if (!shown[index]) return
    chats.set(hit.session_id, {
      id: hit.session_id,
      title: hit.title,
      updatedAt: hit.updated_at,
    })
  })
  return { chats, unread }
}
