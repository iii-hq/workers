import { useLayoutEffect, useMemo, useRef } from 'react'
import type { ChatReading } from '@/hooks/use-chat-reading'
import { endedAt } from '@/lib/read-marks'
import type { Conversation } from '@/types/chat'
import { browserListState } from './browser-list-state'

/**
 * Failures the reader has looked at: a chat's row says "Failed" until the chat
 * was opened, like a finished one says "Done". On another device that is the
 * session's read mark. What this browser saw is kept here as well: a sub-agent
 * has no mark, nor has any chat on an older engine. Each chat is kept with the
 * time it had then, so a failure from while this browser was closed is new.
 */
export const SEEN_FAILURES_KEY = 'iii-chat-seen-failures'

type SeenFailures = Readonly<Record<string, number>>
type Row = Pick<
  Conversation,
  'id' | 'status' | 'updatedAt' | 'statusSince' | 'statusChangedAt'
>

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
): SeenFailures {
  const next = new Map(Object.entries(seen))
  for (const chat of conversations) {
    const { id, updatedAt } = chat
    if (chat.status !== 'error') {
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
 * `readAt`: how far the person has seen a chat, on any device.
 */
export function useSeenFailures(
  conversations: readonly Row[],
  visible: ReadonlySet<string>,
  current: boolean,
  readAt: ChatReading['readAt'],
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
        nextSeenFailures(known, new Map(), conversations, visible),
      )
      previous.current = new Map()
      outdated.current = new WeakSet(conversations)
      return
    }
    seenFailures.update((known) =>
      nextSeenFailures(known, previous.current, conversations, visible),
    )
    previous.current = new Map(
      conversations
        .filter((c) => !outdated.current.has(c))
        .map((c) => [c.id, c]),
    )
  }, [conversations, visible, current])
  return useMemo(
    () =>
      new Set(
        conversations
          .filter(
            (c) =>
              c.status === 'error' &&
              (seen[c.id] >= c.updatedAt || (readAt(c.id) ?? 0) >= endedAt(c)),
          )
          .map((c) => c.id),
      ),
    [conversations, seen, readAt],
  )
}
