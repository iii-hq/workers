import { useEffect, useRef, useState } from 'react'
import { IDLE_COMPACTED_REASON } from '@/lib/idle-compaction'
import type { Conversation } from '@/types/chat'

/** What the harness calls a chat that compacts. */
const COMPACTING_REASON = 'compacting context'

/**
 * Chats whose turn finished while the reader was looking elsewhere, until
 * they open them: the chat list's green check. Per browser, like pins — it
 * is the reader's own "read" state, not the session's.
 */
export const FINISHED_UNSEEN_KEY = 'iii-chat-finished-unseen'

function load(): ReadonlySet<string> {
  if (typeof window === 'undefined') return new Set()
  try {
    const raw = window.localStorage.getItem(FINISHED_UNSEEN_KEY)
    const parsed: unknown = raw ? JSON.parse(raw) : []
    return new Set(
      Array.isArray(parsed)
        ? parsed.filter((id): id is string => typeof id === 'string')
        : [],
    )
  } catch {
    return new Set()
  }
}

function save(ids: ReadonlySet<string>): void {
  if (typeof window === 'undefined') return
  try {
    if (ids.size === 0) window.localStorage.removeItem(FINISHED_UNSEEN_KEY)
    else
      window.localStorage.setItem(FINISHED_UNSEEN_KEY, JSON.stringify([...ids]))
  } catch {
    /* Private mode or a full store: the mark simply does not persist. */
  }
}

type Row = Pick<
  Conversation,
  'id' | 'status' | 'statusReason' | 'parentId' | 'depth'
>

/** What a chat was last seen doing. */
export type Seen = Conversation['status'] | 'compacting'
const seenAs = (c: Row): Seen =>
  c.status === 'working' && c.statusReason === COMPACTING_REASON
    ? 'compacting'
    : c.status

/** Unseen ids kept for chats not in the list (still loading, or deleted). */
const MAX_UNSEEN = 200

/**
 * The next unseen set, from the statuses seen last time and now. A root chat
 * joins it when a turn ends cleanly (`working` → `done`, not a stop) while it
 * is not on screen; it leaves when it is on screen or starts working again.
 * A chat that only compacts keeps its mark, and gets none for it; a turn that
 * ended before still counts when the page slept over both.
 * An id missing from the list keeps its mark (the list may still be
 * loading). Pure: no transition is read from a first snapshot, so loading
 * the list never marks anything.
 */
export function nextFinishedUnseen(
  unseen: ReadonlySet<string>,
  previous: ReadonlyMap<string, Seen>,
  conversations: readonly Row[],
  visible: ReadonlySet<string>,
): ReadonlySet<string> {
  const listed = new Map(conversations.map((c) => [c.id, c]))
  const next = new Set<string>()
  for (const id of unseen) {
    const c = listed.get(id)
    if (!c) next.add(id)
    else if (visible.has(id)) continue
    else if (c.status !== 'working' || c.statusReason === COMPACTING_REASON)
      next.add(id)
  }
  for (const c of conversations) {
    if (visible.has(c.id) || next.has(c.id)) continue
    const before = previous.get(c.id)
    const child = !!c.parentId || (c.depth ?? 0) > 0
    if (
      !child &&
      (before === 'working' ||
        (before === 'compacting' &&
          c.statusReason !== IDLE_COMPACTED_REASON)) &&
      c.status === 'done' &&
      c.statusReason !== 'stopped'
    ) {
      next.add(c.id)
    }
  }
  const capped =
    next.size > MAX_UNSEEN ? new Set([...next].slice(-MAX_UNSEEN)) : next
  const same =
    capped.size === unseen.size && [...capped].every((id) => unseen.has(id))
  return same ? unseen : capped
}

/**
 * Track which chats finished unseen. `visible` are the chats on screen (the
 * open one); opening a chat clears its mark. Shared across tabs through the
 * storage event.
 */
export function useFinishedUnseen(
  conversations: readonly Row[],
  visible: ReadonlySet<string>,
): ReadonlySet<string> {
  const [unseen, setUnseen] = useState<ReadonlySet<string>>(load)
  const previous = useRef<ReadonlyMap<string, Seen>>(new Map())

  useEffect(() => {
    setUnseen((current) => {
      const next = nextFinishedUnseen(
        current,
        previous.current,
        conversations,
        visible,
      )
      if (next !== current) save(next)
      return next
    })
    previous.current = new Map(conversations.map((c) => [c.id, seenAs(c)]))
  }, [conversations, visible])

  useEffect(() => {
    const onStorage = (event: StorageEvent) => {
      if (event.key === FINISHED_UNSEEN_KEY) setUnseen(load())
    }
    window.addEventListener('storage', onStorage)
    return () => window.removeEventListener('storage', onStorage)
  }, [])

  return unseen
}
