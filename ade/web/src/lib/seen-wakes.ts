import { useEffect, useMemo } from 'react'
import type { ChatReading } from '@/hooks/use-chat-reading'
import { wokeAt } from '@/lib/chat-snooze'
import type { Conversation } from '@/types/chat'
import { browserListState } from './browser-list-state'

/**
 * Chats that woke from a snooze by themselves and were not opened since: their
 * rows say "Woke". On another device that is the session's read mark. What this
 * browser saw is kept here as well, for an engine without marks, and since when
 * wakes are news in it.
 */
export const SEEN_WAKES_KEY = 'iii-chat-seen-wakes'

interface SeenWakes {
  /** When this browser began to keep it: earlier wakes are no news here. */
  readonly since: number
  /** The wake time that was seen, by chat. */
  readonly seen: Readonly<Record<string, number>>
}

/** Kept for chats that are not in the list, which may still be loading. */
const MAX_SEEN = 200

function load(): SeenWakes {
  const fresh = () => ({ since: Date.now(), seen: {} })
  if (typeof window === 'undefined') return fresh()
  try {
    const parsed = JSON.parse(
      window.localStorage.getItem(SEEN_WAKES_KEY) ?? 'null',
    ) as Partial<SeenWakes> | null
    if (typeof parsed?.since !== 'number') return fresh()
    return {
      since: parsed.since,
      seen: Object.fromEntries(
        Object.entries(parsed.seen ?? {}).filter(
          ([, at]) => typeof at === 'number',
        ),
      ),
    }
  } catch {
    return fresh()
  }
}

function save(wakes: SeenWakes): void {
  try {
    window.localStorage.setItem(SEEN_WAKES_KEY, JSON.stringify(wakes))
  } catch {
    /* Private mode or a full store: the wake simply shows again. */
  }
}

const seenWakes = browserListState(SEEN_WAKES_KEY, load, save)

type Row = Pick<Conversation, 'id' | 'snoozed'>

/** What was seen by now: those on screen join. */
export function nextSeenWakes(
  wakes: SeenWakes,
  conversations: readonly Row[],
  visible: ReadonlySet<string>,
  now: number,
): SeenWakes {
  const next = new Map(Object.entries(wakes.seen))
  for (const chat of conversations) {
    const at = wokeAt(chat, now)
    if (at === undefined || !visible.has(chat.id)) continue
    if (next.get(chat.id) === at) continue
    next.delete(chat.id)
    next.set(chat.id, at)
  }
  const kept = [...next].slice(-MAX_SEEN)
  const same =
    kept.length === Object.keys(wakes.seen).length &&
    kept.every(([id, at]) => wakes.seen[id] === at)
  return same ? wakes : { ...wakes, seen: Object.fromEntries(kept) }
}

/** The chats that woke at `now` or before and wait to be opened. `readAt`: how
 *  far the person has seen a chat, on any device. */
export function useWokenChats(
  conversations: readonly Row[],
  visible: ReadonlySet<string>,
  now: number,
  readAt: ChatReading['readAt'],
): ReadonlySet<string> {
  const wakes = seenWakes.use()
  const any = conversations.some((c) => c.snoozed !== undefined)
  useEffect(() => {
    if (!any) return
    // The first look says since when wakes are news.
    if (window.localStorage.getItem(SEEN_WAKES_KEY) === null)
      save(seenWakes.read())
    seenWakes.update((known) =>
      nextSeenWakes(known, conversations, visible, now),
    )
  }, [any, conversations, visible, now])
  return useMemo(
    () =>
      new Set(
        conversations
          .filter((chat) => {
            const at = wokeAt(chat, now)
            return (
              at !== undefined &&
              at > wakes.since &&
              wakes.seen[chat.id] !== at &&
              (readAt(chat.id) ?? 0) < at
            )
          })
          .map((chat) => chat.id),
      ),
    [conversations, now, wakes, readAt],
  )
}
