import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import type { ChatReading } from '@/hooks/use-chat-reading'
import {
  endedAt,
  hasResult,
  isUnread,
  newsAt,
  type ReadableChat,
} from '@/lib/read-marks'
import type { Conversation } from '@/types/chat'

/**
 * Chats whose turn finished while the reader was looking elsewhere, until
 * they open them: the chat list's green check. Kept with the session, for
 * every device; by an engine that keeps no read marks, per browser under this
 * key.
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

/** Unseen ids kept for chats not in the list (still loading, or deleted). */
const MAX_UNSEEN = 200

/**
 * The next unseen set, from the statuses seen last time and now. A root chat
 * joins it when a turn ends cleanly (`working` → `done`, not a stop) while it
 * is not on screen; it leaves when it is on screen or starts working again.
 * An id missing from the list keeps its mark (the list may still be
 * loading). Pure: no transition is read from a first snapshot, so loading
 * the list never marks anything.
 */
export function nextFinishedUnseen(
  unseen: ReadonlySet<string>,
  previous: ReadonlyMap<string, Conversation['status']>,
  conversations: readonly Row[],
  visible: ReadonlySet<string>,
): ReadonlySet<string> {
  const listed = new Map(conversations.map((c) => [c.id, c]))
  const next = new Set<string>()
  for (const id of unseen) {
    const c = listed.get(id)
    if (!c || (!visible.has(id) && c.status !== 'working')) next.add(id)
  }
  for (const c of conversations) {
    if (visible.has(c.id) || next.has(c.id)) continue
    const child = !!c.parentId || (c.depth ?? 0) > 0
    if (
      !child &&
      previous.get(c.id) === 'working' &&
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

const NONE: ReadonlySet<string> = new Set()
const RETRY_MS = 30_000

const onVisibility = (tell: () => void) => {
  document.addEventListener('visibilitychange', tell)
  return () => document.removeEventListener('visibilitychange', tell)
}
const isShown = () => document.visibilityState !== 'hidden'

/**
 * The chats that finished unseen. `visible` are the chats on screen (the open
 * one): while the page is looked at and their text is there, what they say is
 * read, a failure and a wake up to `now` with it. `failed` is one on screen
 * whose text could not be loaded.
 */
export function useFinishedUnseen(
  conversations: readonly ReadableChat[],
  visible: ReadonlySet<string>,
  reading: ChatReading,
  now: number,
  failed: string | null = null,
): ReadonlySet<string> {
  const shown = useSyncExternalStore(onVisibility, isShown, () => true)
  const inSight = shown ? visible : NONE
  const { available, asking, readAt, read } = reading
  const here = useUnseenHere(conversations, visible, !available)
  const unread = useMemo(() => {
    const chats = available
      ? conversations.filter((c) => isUnread(c, readAt(c.id)))
      : []
    return chats.length > 0 ? new Set(chats.map((c) => c.id)) : NONE
  }, [available, conversations, readAt])

  /** The time each chat in sight was read at: one marked unread since stays
   *  unread until it is opened again. */
  const seen = useRef(new Map<string, number>())
  /** Those in sight the engine could not be told about: once more, if the mark
   *  still stands as that read left it. */
  const again = useRef(new Map<string, number | undefined>())
  /** The newest read of each: only that one is tried again. */
  const newest = useRef(new Map<string, symbol>())
  const [tries, setTries] = useState(0)
  // Before the paint, or a chat in sight would be unread for a moment.
  // biome-ignore lint/correctness/useExhaustiveDependencies: another try looks again.
  useLayoutEffect(() => {
    if (!available) return
    for (const id of seen.current.keys())
      if (!visible.has(id)) {
        seen.current.delete(id)
        again.current.delete(id)
        newest.current.delete(id)
      }
    for (const chat of conversations) {
      if (!inSight.has(chat.id)) continue
      const since = newsAt(chat, now)
      if (since === undefined) continue
      const seenAt = seen.current.get(chat.id) ?? 0
      const retry = again.current.has(chat.id)
      if (seenAt >= since && !retry) continue
      const at = readAt(chat.id)
      const ended = endedAt(chat)
      // Its reply was marked unread meanwhile, here or on another device: it
      // stays so, also when the chat wakes.
      const later = retry
        ? at !== again.current.get(chat.id)
        : seenAt >= ended && isUnread(chat, at)
      if (later) {
        again.current.delete(chat.id)
        continue
      }
      const told = (at ?? 0) >= since
      // Nobody has seen what isn't there yet, but for a reply read before.
      if (!told && (chat.hydrated === false || chat.id === failed)) {
        if (hasResult(chat) && !isUnread(chat, at))
          seen.current.set(chat.id, ended)
        continue
      }
      again.current.delete(chat.id)
      seen.current.set(chat.id, since)
      const turn = Symbol(chat.id)
      newest.current.set(chat.id, turn)
      if (told) continue
      void read(chat.id, since).then(({ error, kept }) => {
        if (error === undefined) return
        // Refused or offline: it is still unread, and still on screen.
        setTimeout(() => {
          if (newest.current.get(chat.id) !== turn) return
          again.current.set(chat.id, kept ?? at)
          setTries((n) => n + 1)
        }, RETRY_MS)
      })
    }
  }, [
    available,
    conversations,
    visible,
    inSight,
    readAt,
    read,
    now,
    failed,
    tries,
  ])

  if (available) return unread
  return asking ? NONE : here
}

/** The same as this browser saw it. Shared across tabs through the storage
 *  event. */
function useUnseenHere(
  conversations: readonly Row[],
  visible: ReadonlySet<string>,
  enabled: boolean,
): ReadonlySet<string> {
  const [unseen, setUnseen] = useState<ReadonlySet<string>>(load)
  const previous = useRef<ReadonlyMap<string, Conversation['status']>>(
    new Map(),
  )

  useEffect(() => {
    // The engine keeps them now: what this browser had noted is old.
    if (!enabled) return save(NONE)
    // Taken now: with another update waiting, React runs the one below later.
    const before = previous.current
    previous.current = new Map(conversations.map((c) => [c.id, c.status]))
    setUnseen((current) => {
      const next = nextFinishedUnseen(current, before, conversations, visible)
      if (next !== current) save(next)
      return next
    })
  }, [conversations, visible, enabled])

  useEffect(() => {
    const onStorage = (event: StorageEvent) => {
      if (event.key === FINISHED_UNSEEN_KEY) setUnseen(load())
    }
    window.addEventListener('storage', onStorage)
    return () => window.removeEventListener('storage', onStorage)
  }, [])

  return unseen
}
