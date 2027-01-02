import { useMemo, useState, useSyncExternalStore } from 'react'
import { serialRefresh } from '@/lib/backend/serial-refresh'
import type { ChatBackend } from '@/lib/backend/types'
import { joinedCopies } from '@/lib/joined-copies'
import type { Conversation, ObserverWaiting } from '@/types/chat'

const NONE: ReadonlyMap<string, ObserverWaiting> = new Map()

type Backend = Pick<
  ChatBackend,
  'listWaitingSessions' | 'onAnyObserversChanged'
>

function waitingStore({ listWaitingSessions, onAnyObserversChanged }: Backend) {
  let marks = NONE
  const listeners = new Set<() => void>()
  let stop: (() => void) | undefined
  return {
    read: () => marks,
    subscribe(listener: () => void) {
      listeners.add(listener)
      if (listeners.size === 1 && listWaitingSessions) {
        const loader = serialRefresh(listWaitingSessions, (next) => {
          marks = next
          for (const notify of listeners) notify()
        })
        // Subscribe before reading so a change in between isn't missed.
        const off = onAnyObserversChanged?.(loader.refresh)
        loader.refresh()
        stop = () => {
          off?.()
          loader.reset()
          marks = NONE
        }
      }
      return () => {
        listeners.delete(listener)
        if (!listeners.size) {
          stop?.()
          stop = undefined
        }
      }
    },
  }
}

const stores = new WeakMap<Backend, ReturnType<typeof waitingStore>>()
const empty = waitingStore({})

function storeFor(backend: Backend) {
  if (!backend.listWaitingSessions) return empty
  const held = stores.get(backend)
  if (held) return held
  const store = waitingStore(backend)
  stores.set(backend, store)
  return store
}

/** The sidebar and Related chats share one read and subscription per backend.
 * The last list going out of sight releases both. */
export function useObserverWaiting(
  backend: Backend,
  visible: boolean,
): ReadonlyMap<string, ObserverWaiting> {
  const store = visible ? storeFor(backend) : empty
  return useSyncExternalStore(store.subscribe, store.read, empty.read)
}

/** The same, joined onto the chats of a list. */
export function useChatsWithObserverWaiting(
  conversations: Conversation[],
  backend: Backend,
  visible: boolean,
): Conversation[] {
  return useConversationsWithWaiting(
    conversations,
    useObserverWaiting(backend, visible),
  )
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
  // A hidden list has no marks. Its copies must not evict a visible list’s.
  const [copies] = useState(waitingCopies)
  return useMemo(
    () => withObserverWaiting(conversations, waiting, copies),
    [conversations, waiting, copies],
  )
}
