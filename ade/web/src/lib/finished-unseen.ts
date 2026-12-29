import { useEffect, useMemo, useRef, useState } from 'react'
import type { Conversation } from '@/types/chat'

/**
 * Chats whose turn finished while the reader was looking elsewhere, until
 * they open them: the chat list's green check. Per browser, like pins — it
 * is the reader's own "read" state, not the session's.
 */
export const FINISHED_UNSEEN_KEY = 'iii-chat-finished-unseen'

// Cron may say a finish was quiet after a reload. Remember when the first
// unread answer landed in a schedule's chat. Older marks are just ids.
type Unseen = ReadonlyMap<string, number | null>

function load(): Unseen {
  const marks = new Map<string, number | null>()
  if (typeof window === 'undefined') return marks
  try {
    const raw = window.localStorage.getItem(FINISHED_UNSEEN_KEY)
    const parsed: unknown = raw ? JSON.parse(raw) : []
    if (Array.isArray(parsed)) {
      for (const item of parsed) {
        if (typeof item === 'string') marks.set(item, null)
        else if (
          Array.isArray(item) &&
          typeof item[0] === 'string' &&
          Number.isSafeInteger(item[1])
        )
          marks.set(item[0], item[1])
      }
    }
  } catch {
    // The marks are local to this browser.
  }
  return marks
}

function save(marks: Unseen): void {
  if (typeof window === 'undefined') return
  try {
    if (marks.size === 0) window.localStorage.removeItem(FINISHED_UNSEEN_KEY)
    else {
      const items = [...marks].map(([id, at]) => (at === null ? id : [id, at]))
      window.localStorage.setItem(FINISHED_UNSEEN_KEY, JSON.stringify(items))
    }
  } catch {
    /* Private mode or a full store: the mark simply does not persist. */
  }
}

type Row = Pick<
  Conversation,
  | 'id'
  | 'status'
  | 'statusReason'
  | 'parentId'
  | 'depth'
  | 'sessionMetadata'
  | 'quietThrough'
> & { updatedAt?: number }

/** Unseen ids kept for chats not in the list (still loading, or deleted). */
const MAX_UNSEEN = 200

function scheduled(c: Row): boolean {
  return typeof c.sessionMetadata?.cron_schedule === 'string'
}

/**
 * A clean off-screen finish marks a root chat. Loading the list never
 * does. A schedule can turn out to have found nothing, so keep an older
 * unread answer while it works and remove only a finish cron ruled quiet.
 */
export function nextFinishedUnseen(
  unseen: Unseen,
  previous: ReadonlyMap<string, Conversation['status']>,
  conversations: readonly Row[],
  visible: ReadonlySet<string>,
): Unseen {
  const listed = new Map(conversations.map((c) => [c.id, c]))
  const next = new Map<string, number | null>()
  for (const [id, at] of unseen) {
    const c = listed.get(id)
    if (c) {
      if (visible.has(id)) continue
      if (c.status === 'working' && !scheduled(c)) continue
      if (
        previous.get(id) === 'working' &&
        (c.status === 'error' || c.statusReason === 'stopped')
      )
        continue
      if (
        c.quietThrough !== undefined &&
        at !== null &&
        c.updatedAt !== undefined &&
        at > c.updatedAt &&
        at <= c.quietThrough
      )
        continue
    }
    next.set(id, at)
  }
  for (const c of conversations) {
    if (visible.has(c.id) || next.has(c.id)) continue
    const child = !!c.parentId || (c.depth ?? 0) > 0
    if (
      !child &&
      previous.get(c.id) === 'working' &&
      c.status === 'done' &&
      c.statusReason !== 'stopped' &&
      c.quietThrough === undefined
    ) {
      // A new chat can finish before its first metadata read.
      const date = scheduled(c) || !c.sessionMetadata
      next.set(c.id, date ? (c.updatedAt ?? null) : null)
    }
  }
  const capped =
    next.size > MAX_UNSEEN ? new Map([...next].slice(-MAX_UNSEEN)) : next
  const same =
    capped.size === unseen.size &&
    [...capped].every(([id, at]) => unseen.get(id) === at)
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
  const [unseen, setUnseen] = useState<Unseen>(load)
  const previous = useRef<ReadonlyMap<string, Conversation['status']>>(
    new Map(),
  )

  useEffect(() => {
    // Taken now: with another update waiting, React runs the one below later.
    const before = previous.current
    previous.current = new Map(conversations.map((c) => [c.id, c.status]))
    setUnseen((current) => {
      const next = nextFinishedUnseen(current, before, conversations, visible)
      if (next !== current) save(next)
      return next
    })
  }, [conversations, visible])

  useEffect(() => {
    const onStorage = (event: StorageEvent) => {
      if (event.key !== FINISHED_UNSEEN_KEY) return
      // Another tab may have seen the finish but not cron's verdict yet.
      const marks = load()
      const next = nextFinishedUnseen(marks, new Map(), conversations, visible)
      if (next !== marks) save(next)
      setUnseen(next)
    }
    window.addEventListener('storage', onStorage)
    return () => window.removeEventListener('storage', onStorage)
  }, [conversations, visible])

  return useMemo(() => new Set(unseen.keys()), [unseen])
}
