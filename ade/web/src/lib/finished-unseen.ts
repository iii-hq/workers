import { useEffect, useRef, useState } from 'react'
import { quietRun } from '@/lib/quiet-run'
import type { Conversation } from '@/types/chat'

/** Older consoles read and write only the plain list of ids. */
export const FINISHED_UNSEEN_KEY = 'iii-chat-finished-unseen'
export const SCHEDULED_UNSEEN_KEY = 'iii-chat-scheduled-unseen'
const MAX_UNSEEN = 200
const MAX_SCHEDULED = 200

type Row = Pick<
  Conversation,
  | 'id'
  | 'status'
  | 'statusReason'
  | 'parentId'
  | 'depth'
  | 'sessionMetadata'
  | 'serverStatusUpdatedAt'
>
type Statuses = ReadonlyMap<string, Conversation['status']>
type Finishes = Map<string, Set<number>>

function finishes(raw: string | null): Finishes {
  const map: Finishes = new Map()
  try {
    const value: unknown = raw && JSON.parse(raw)
    if (value && typeof value === 'object' && !Array.isArray(value)) {
      for (const [id, times] of Object.entries(value)) {
        if (!Array.isArray(times)) continue
        const valid = times.filter((t): t is number => Number.isSafeInteger(t))
        if (valid.length) map.set(id, new Set(valid))
      }
    }
  } catch {
    // A broken value cannot tell us which replies were read.
  }
  return map
}

// A full store can still be read. Keep a failed write in this tab until
// the stored value actually changes.
type Snapshot = { stored: string | null; value: string | null }

function read(key: string, prior?: Snapshot): Snapshot {
  try {
    const stored = window.localStorage.getItem(key)
    return prior && prior.stored === stored ? prior : { stored, value: stored }
  } catch {
    return prior ?? { stored: null, value: null }
  }
}

function write(key: string, prior: Snapshot, value: string | null): Snapshot {
  if (value === prior.value) return prior
  try {
    if (value === null) window.localStorage.removeItem(key)
    else window.localStorage.setItem(key, value)
    return { stored: value, value }
  } catch {
    return { stored: prior.stored, value }
  }
}

function ids(raw: string | null): Set<string> {
  try {
    const value: unknown = raw && JSON.parse(raw)
    if (Array.isArray(value))
      return new Set(value.filter((v) => typeof v === 'string'))
  } catch {
    // Use the other key even if this one cannot be read.
  }
  return new Set()
}

function scheduled(c: Row): boolean {
  // A new chat can finish before its metadata arrives.
  return (
    typeof c.sessionMetadata?.cron_schedule === 'string' ||
    (!c.sessionMetadata && c.serverStatusUpdatedAt !== undefined)
  )
}

function finished(c: Row, previous: Statuses): boolean {
  return (
    !c.parentId &&
    (c.depth ?? 0) === 0 &&
    previous.get(c.id) === 'working' &&
    c.status === 'done' &&
    c.statusReason !== 'stopped'
  )
}

/** A scheduled check cannot clear an older, undated unread answer. */
export function nextFinishedUnseen(
  unseen: ReadonlySet<string>,
  previous: Statuses,
  conversations: readonly Row[],
  visible: ReadonlySet<string>,
): ReadonlySet<string> {
  const next = new Set(unseen)
  for (const c of conversations) {
    if (visible.has(c.id) || (c.status === 'working' && !scheduled(c))) {
      next.delete(c.id)
    } else if (
      finished(c, previous) &&
      (!scheduled(c) || !Number.isSafeInteger(c.serverStatusUpdatedAt))
    ) {
      next.add(c.id)
    }
  }
  const capped =
    next.size > MAX_UNSEEN && next.size > unseen.size
      ? new Set([...next].slice(-MAX_UNSEEN))
      : next
  return sameIds(capped, unseen) ? unseen : capped
}

function sameIds(a: ReadonlySet<string>, b: ReadonlySet<string>) {
  return a.size === b.size && [...a].every((id) => b.has(id))
}

/** Another tab may have missed a finish this tab saw. Merge its additions
 * and honour removals only for times that its write actually replaced. */
function mergeFinishes(stored: Finishes, local: Finishes, event: StorageEvent) {
  const before = finishes(event.oldValue)
  const after = finishes(event.newValue)
  for (const [id, times] of local) {
    for (const time of times) {
      if (before.get(id)?.has(time) && !after.get(id)?.has(time)) continue
      const merged = stored.get(id) ?? new Set<number>()
      merged.add(time)
      stored.set(id, merged)
    }
  }
}

function updateFinishes(
  scheduledMarks: Finishes,
  plain: Set<string>,
  previous: Statuses,
  conversations: readonly Row[],
  visible: ReadonlySet<string>,
) {
  for (const c of conversations) {
    if (visible.has(c.id)) {
      scheduledMarks.delete(c.id)
      continue
    }
    const times = scheduledMarks.get(c.id) ?? new Set<number>()
    const at = c.serverStatusUpdatedAt
    if (
      scheduled(c) &&
      finished(c, previous) &&
      at !== undefined &&
      Number.isSafeInteger(at)
    )
      times.add(at)

    const quiet = quietRun(c)
    if (quiet) {
      for (const time of times) {
        if (quiet.previous < time && time <= quiet.through) times.delete(time)
      }
    }
    if (!times.size) scheduledMarks.delete(c.id)
    else if (
      times.size > MAX_SCHEDULED ||
      (!scheduledMarks.has(c.id) && scheduledMarks.size >= MAX_SCHEDULED)
    ) {
      // Out of space for dates: keep an unread id until the chat is opened.
      plain.add(c.id)
      scheduledMarks.delete(c.id)
    } else scheduledMarks.set(c.id, times)
  }
}

function load() {
  return {
    plain: read(FINISHED_UNSEEN_KEY),
    scheduled: read(SCHEDULED_UNSEEN_KEY),
  }
}

function unread(marks: ReturnType<typeof load>) {
  return new Set([
    ...ids(marks.plain.value),
    ...finishes(marks.scheduled.value).keys(),
  ])
}

/** The list's green check is per browser and shared across its tabs. */
export function useFinishedUnseen(
  conversations: readonly Row[],
  visible: ReadonlySet<string>,
): ReadonlySet<string> {
  const [initial] = useState(load)
  const marks = useRef(initial)
  const [unseen, setUnseen] = useState(() => unread(initial))
  const previous = useRef<Statuses>(new Map())

  useEffect(() => {
    function sync(before: Statuses, event?: StorageEvent) {
      // Read both keys just before writing. A newer finish may already be
      // stored even though this tab has yet to receive the storage event.
      const plain = read(FINISHED_UNSEEN_KEY, marks.current.plain)
      const dated = read(SCHEDULED_UNSEEN_KEY, marks.current.scheduled)
      const times = finishes(dated.value)
      if (event?.key === SCHEDULED_UNSEEN_KEY) {
        mergeFinishes(times, finishes(marks.current.scheduled.value), event)
      }
      const next = new Set(
        nextFinishedUnseen(ids(plain.value), before, conversations, visible),
      )
      updateFinishes(times, next, before, conversations, visible)
      const entries = [...times].map(([id, dates]) => [
        id,
        [...dates].sort((a, b) => a - b),
      ])
      marks.current = {
        plain: write(
          FINISHED_UNSEEN_KEY,
          plain,
          next.size ? JSON.stringify([...next]) : null,
        ),
        scheduled: write(
          SCHEDULED_UNSEEN_KEY,
          dated,
          times.size ? JSON.stringify(Object.fromEntries(entries)) : null,
        ),
      }
      const all = new Set([...next, ...times.keys()])
      setUnseen((current) => (sameIds(current, all) ? current : all))
    }

    const before = previous.current
    previous.current = new Map(conversations.map((c) => [c.id, c.status]))
    sync(before)
    const onStorage = (event: StorageEvent) => {
      if (
        event.key === FINISHED_UNSEEN_KEY ||
        event.key === SCHEDULED_UNSEEN_KEY
      )
        sync(new Map(), event)
    }
    window.addEventListener('storage', onStorage)
    return () => window.removeEventListener('storage', onStorage)
  }, [conversations, visible])

  return unseen
}
