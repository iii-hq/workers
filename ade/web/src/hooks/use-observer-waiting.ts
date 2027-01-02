import { useEffect, useMemo, useState } from 'react'
import { serialRefresh } from '@/lib/backend/serial-refresh'
import type { ChatBackend } from '@/lib/backend/types'
import { joinedCopies } from '@/lib/joined-copies'
import type { Conversation, ObserverWaiting } from '@/types/chat'

const NONE: ReadonlyMap<string, ObserverWaiting> = new Map()

/**
 * Which sessions a live observer will notify, kept current by the harness's
 * observers doorbell. Empty on a backend (or an older harness) that cannot
 * say, so the list just shows no waiting marks.
 */
export function useObserverWaiting(
  backend: Pick<ChatBackend, 'listWaitingSessions' | 'onAnyObserversChanged'>,
  /** Only while the chat list is on screen. */
  enabled = true,
): ReadonlyMap<string, ObserverWaiting> {
  const [waiting, setWaiting] = useState(NONE)
  const { listWaitingSessions, onAnyObserversChanged } = backend
  useEffect(() => {
    if (!enabled || !listWaitingSessions) return
    const loader = serialRefresh(listWaitingSessions, setWaiting)
    // Subscribe before the first read so a change in the gap is not missed.
    const off = onAnyObserversChanged?.(loader.refresh)
    loader.refresh()
    return () => {
      off?.()
      loader.reset()
      setWaiting(NONE)
    }
  }, [enabled, listWaitingSessions, onAnyObserversChanged])
  return waiting
}

/** What one list keeps of the chats that wait (`joinedCopies`). */
export const waitingCopies = () =>
  joinedCopies<ObserverWaiting | undefined>((c, waitingOn) => {
    if (waitingOn) return { ...c, waitingOn }
    const { waitingOn: _gone, ...rest } = c
    return rest
  })

/** Join the waiting marks onto the list, keeping every untouched row's identity. */
export function withObserverWaiting(
  conversations: Conversation[],
  waiting: ReadonlyMap<string, ObserverWaiting>,
  withWaiting = waitingCopies(),
): Conversation[] {
  let changed = false
  const next = conversations.map((c) => {
    const waitingOn = waiting.get(c.id)
    if (waitingOn === c.waitingOn) return c
    changed = true
    return withWaiting(c, waitingOn)
  })
  return changed ? next : conversations
}

/** `withObserverWaiting`, memoised on its inputs. */
export function useConversationsWithWaiting(
  conversations: Conversation[],
  waiting: ReadonlyMap<string, ObserverWaiting>,
): Conversation[] {
  // Each list reads marks of its own, so it keeps copies of its own.
  const [copies] = useState(waitingCopies)
  return useMemo(
    () => withObserverWaiting(conversations, waiting, copies),
    [conversations, waiting, copies],
  )
}
