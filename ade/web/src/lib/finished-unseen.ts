import { useEffect, useRef, useState } from 'react'
import { storageKeys } from '@/lib/engine-storage'
import { quietRun } from '@/lib/quiet-run'
import type { Conversation } from '@/types/chat'

/** Older consoles read and write only the plain list of ids. */
export const FINISHED_UNSEEN_KEY = 'iii-chat-finished-unseen'
export const SCHEDULED_UNSEEN_PREFIX = 'iii-chat-scheduled-unseen:'
const MAX_UNSEEN = 200
/** Of one chat, from each end: enough to know that something is unread. */
const KEPT_FINISHES = 10

type Row = Pick<
  Conversation,
  | 'id'
  | 'status'
  | 'statusReason'
  | 'parentId'
  | 'depth'
  | 'kind'
  | 'serverActivityAt'
  | 'sessionMetadata'
  | 'serverStatusUpdatedAt'
> &
  Partial<Pick<Conversation, 'createdAt' | 'messages'>>
type Statuses = ReadonlyMap<string, Conversation['status']>
type Finish = { id: string; at: number }

function load(local = new Map<string, Finish>()) {
  const ids = new Set<string>()
  const plain: ReadonlySet<string> = ids
  const dated = new Map(local)
  try {
    for (const key of storageKeys(localStorage)) {
      if (!key.startsWith(SCHEDULED_UNSEEN_PREFIX)) continue
      const colon = key.lastIndexOf(':')
      const id = key.slice(SCHEDULED_UNSEEN_PREFIX.length, colon)
      const at = Number(key.slice(colon + 1))
      if (id && Number.isSafeInteger(at)) dated.set(key, { id, at })
    }
    const raw = localStorage.getItem(FINISHED_UNSEEN_KEY)
    const saved: unknown = raw && JSON.parse(raw)
    if (Array.isArray(saved)) {
      for (const id of saved) if (typeof id === 'string') ids.add(id)
    }
  } catch {
    // Storage may be unavailable. This tab can still keep its marks.
  }
  return { plain, dated, local }
}

function write(key: string, value: string | null): boolean {
  try {
    if (value === null) localStorage.removeItem(key)
    else localStorage.setItem(key, value)
    return true
  } catch {
    return false
  }
}

function scheduled(c: Row): boolean {
  // A new chat can finish before its metadata arrives.
  return (
    c.kind === 'automation' ||
    ((!c.kind || !c.sessionMetadata) && c.serverStatusUpdatedAt !== undefined)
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

function sameIds(a: ReadonlySet<string>, b: ReadonlySet<string>) {
  return a.size === b.size && [...a].every((id) => b.has(id))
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

type Marks = ReturnType<typeof load>

function unread({ plain, dated }: Marks) {
  const ids = new Set(plain)
  for (const { id } of dated.values()) ids.add(id)
  return ids
}

/** A verdict can race another tab writing a newer finish. Each write or
 * removal touches only the one finish it knows about. */
function update(
  marks: Marks,
  previous: Statuses,
  rows: readonly Row[],
  visible: ReadonlySet<string>,
) {
  const { dated, local } = marks
  const forget = (key: string) => {
    write(key, null)
    dated.delete(key)
    local.delete(key)
  }
  const quiet = new Map(rows.map((c) => [c.id, quietRun(c)]))
  for (const c of rows) {
    const at = c.serverStatusUpdatedAt
    if (
      !visible.has(c.id) &&
      scheduled(c) &&
      finished(c, previous) &&
      at !== undefined &&
      Number.isSafeInteger(at)
    ) {
      const key = `${SCHEDULED_UNSEEN_PREFIX}${c.id}:${at}`
      const finish = { id: c.id, at }
      dated.set(key, finish)
      if (!write(key, '1')) local.set(key, finish)
    }
  }
  for (const [key, { id, at }] of dated) {
    const run = quiet.get(id)
    if (visible.has(id) || run?.through === at) {
      forget(key)
    }
  }

  // Any one of them keeps the chat unread, so those in between can go.
  const byChat = new Map<string, string[]>()
  for (const [key, { id }] of [...dated].sort((a, b) => a[1].at - b[1].at)) {
    byChat.set(id, [...(byChat.get(id) ?? []), key])
  }
  for (const keys of byChat.values()) {
    for (const key of keys.slice(KEPT_FINISHES, -KEPT_FINISHES)) forget(key)
  }

  const next = nextFinishedUnseen(marks.plain, previous, rows, visible)
  if (!sameIds(next, marks.plain)) {
    write(FINISHED_UNSEEN_KEY, next.size ? JSON.stringify([...next]) : null)
    marks.plain = next
  }
  return unread(marks)
}

/** The list's green check is per browser and shared across its tabs. */
export function useFinishedUnseen(
  conversations: readonly Row[],
  visible: ReadonlySet<string>,
): ReadonlySet<string> {
  const [initial] = useState(() => load())
  const marks = useRef(initial)
  const [unseen, setUnseen] = useState(() => unread(initial))
  const previous = useRef<Statuses>(new Map())
  const onScreen = useRef(visible)

  useEffect(() => {
    function sync(before: Statuses) {
      const next = update(marks.current, before, conversations, visible)
      setUnseen((current) => (sameIds(current, next) ? current : next))
    }
    // A mark can already be stored when the chat opens, before its event.
    if (!sameIds(onScreen.current, visible)) {
      marks.current = load(marks.current.local)
      onScreen.current = visible
    }
    sync(previous.current)
    previous.current = new Map(conversations.map((c) => [c.id, c.status]))
    const onStorage = () => {
      marks.current = load(marks.current.local)
      sync(new Map())
    }
    window.addEventListener('storage', onStorage)
    return () => window.removeEventListener('storage', onStorage)
  }, [conversations, visible])

  return unseen
}
