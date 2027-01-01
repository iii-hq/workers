import { useLayoutEffect, useMemo, useRef } from 'react'
import type { Conversation } from '@/types/chat'
import { browserListState } from './browser-list-state'

/**
 * Failures the reader has looked at: a chat's row says "Failed" until the chat
 * was opened, like a finished one says "Done". Per browser, as that is the
 * reader's own state, and one for the page, whichever list shows it. Each chat
 * is kept with the time it had then, so a failure from while this browser was
 * closed is new.
 */
export const SEEN_FAILURES_KEY = 'iii-chat-seen-failures'

type SeenFailures = Readonly<Record<string, number>>
type Row = Pick<Conversation, 'id' | 'status' | 'updatedAt' | 'statusSince'>
/** The chats that go on by themselves, by id. */
type GoesOn = Pick<ReadonlyMap<string, unknown>, 'has'>
const NOBODY: GoesOn = new Set<string>()

/** Kept for chats that are not in the list, which may still be loading. */
const MAX_SEEN = 200

function load(): SeenFailures {
  if (typeof window === 'undefined') return {}
  try {
    const parsed: unknown = JSON.parse(
      window.localStorage.getItem(SEEN_FAILURES_KEY) ?? '{}',
    )
    if (typeof parsed !== 'object' || parsed === null) return {}
    return Object.fromEntries(
      Object.entries(parsed).filter(([, at]) => typeof at === 'number'),
    )
  } catch {
    return {}
  }
}

function save(seen: SeenFailures): void {
  try {
    window.localStorage.setItem(SEEN_FAILURES_KEY, JSON.stringify(seen))
  } catch {
    /* Private mode or a full store: the failure simply shows again. */
  }
}

const seenFailures = browserListState(SEEN_FAILURES_KEY, load, save)

/**
 * The failures seen by now: those on screen join, those worked past leave. A
 * chat's time also moves when it is renamed, so one that was seen and has been
 * failed ever since `previous` takes its new time along.
 */
export function nextSeenFailures(
  seen: SeenFailures,
  previous: ReadonlyMap<string, Row>,
  conversations: readonly Row[],
  visible: ReadonlySet<string>,
  goesOn: GoesOn = NOBODY,
): SeenFailures {
  const next = new Map(Object.entries(seen))
  for (const chat of conversations) {
    const { id, updatedAt } = chat
    // One that goes on by itself has not failed yet: should it, that is new.
    if (chat.status !== 'error' || goesOn.has(id)) {
      next.delete(id)
      continue
    }
    const before = previous.get(id)
    const sameFailure =
      before?.status === 'error' &&
      before.statusSince?.since === chat.statusSince?.since &&
      seen[id] >= before.updatedAt
    // Only ever later: another tab may know a newer time than this one.
    const known = next.get(id) ?? Number.NEGATIVE_INFINITY
    if ((visible.has(id) || sameFailure) && known < updatedAt) {
      // Again at the end: the oldest go first when there are too many.
      next.delete(id)
      next.set(id, updatedAt)
    }
  }
  const kept = [...next].slice(-MAX_SEEN)
  const same =
    kept.length === Object.keys(seen).length &&
    kept.every(([id, at]) => seen[id] === at)
  return same ? seen : Object.fromEntries(kept)
}

/**
 * The failed chats whose failure was looked at. `visible`: those on screen.
 * `current`: the list is connected and read, so nothing was missed since.
 */
export function useSeenFailures(
  conversations: readonly Row[],
  visible: ReadonlySet<string>,
  current: boolean,
  goesOn: GoesOn = NOBODY,
): ReadonlySet<string> {
  const seen = seenFailures.use()
  const previous = useRef<ReadonlyMap<string, Row>>(new Map())
  /* The rows as they stood while turns could end unheard. One is nothing to
     compare with until it was read again, which can be after the others. */
  const outdated = useRef<WeakSet<Row>>(new WeakSet())
  // Before the paint: a rename would flash "Failed" otherwise.
  useLayoutEffect(() => {
    if (!current) {
      // What is on screen is looked at all the same.
      seenFailures.update((known) =>
        nextSeenFailures(known, new Map(), conversations, visible, goesOn),
      )
      previous.current = new Map()
      outdated.current = new WeakSet(conversations)
      return
    }
    seenFailures.update((known) =>
      nextSeenFailures(known, previous.current, conversations, visible, goesOn),
    )
    previous.current = new Map(
      conversations
        .filter((c) => !outdated.current.has(c))
        .map((c) => [c.id, c]),
    )
  }, [conversations, visible, current, goesOn])
  return useMemo(
    () =>
      new Set(
        conversations
          .filter((c) => c.status === 'error' && seen[c.id] >= c.updatedAt)
          .map((c) => c.id),
      ),
    [conversations, seen],
  )
}
