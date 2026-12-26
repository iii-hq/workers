import { useEffect, useRef, useState } from 'react'
import { entryIdOfMessage } from '@/lib/sessions/entry-mapper'
import type { Message } from '@/types/chat'
import { CHECKLIST_SUFFIX } from './checklist/checklist'
import { readReadingPlace } from './reading-place'

/** A chat doesn't stay hidden for longer than this for its place's sake. */
const LONGEST_WAIT_MS = 3000

/**
 * A chat left in older history opens with its newest page only. This loads the
 * pages back to the place it was left at, once. True while they are on their
 * way: the chat shows after that, or it would open somewhere else and jump.
 */
export function useLoadReadingPlace({
  chat,
  messages,
  hydrated,
  hasMore,
  outranked,
  loadBackTo,
}: {
  chat: string
  messages: readonly Message[]
  hydrated: boolean
  hasMore: boolean
  /** Something else says where this chat opens. */
  outranked: boolean
  loadBackTo: ((entryId: string) => Promise<void>) | undefined
}): boolean {
  const [place] = useState(() => readReadingPlace(chat))
  const [settled, setSettled] = useState(place === null)
  const waiting =
    !settled &&
    hydrated &&
    hasMore &&
    !outranked &&
    loadBackTo !== undefined &&
    !messages.some(
      (message) =>
        `${message.id}${CHECKLIST_SUFFIX}` === place?.entry ||
        message.id === place?.entry ||
        // It says where the chat opens, too.
        (message.role === 'function-call' && message.pendingApproval),
    )
  const asked = useRef(false)
  useEffect(() => {
    if (settled || !hydrated) return
    if (!waiting || !place || !loadBackTo) {
      // Decided once, when the chat opens: not when a page lands later.
      setSettled(true)
      return
    }
    const timer = setTimeout(() => setSettled(true), LONGEST_WAIT_MS)
    if (!asked.current) {
      asked.current = true
      void loadBackTo(entryIdOfMessage(place.entry))
        .catch(() => {})
        .then(() => setSettled(true))
    }
    return () => clearTimeout(timer)
  }, [settled, hydrated, waiting, place, loadBackTo])
  return waiting
}
