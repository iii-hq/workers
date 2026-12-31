/**
 * The pins the engine keeps (`session::pin`), for `useChatPlacement`: the same
 * chats in the same order on every device. Pins this browser kept by itself
 * before are handed over once, each let go here only when it has arrived.
 */
import { useCallback, useEffect, useMemo, useSyncExternalStore } from 'react'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import {
  type ChatPin,
  inPinOrder,
  type PinPlace,
  pinAt,
  pinIn,
} from '@/lib/chat-pins'
import { browserPins } from '@/lib/pinned-conversations'
import {
  createSessionMarks,
  type MarkResult,
  type SessionMarks,
} from '@/lib/session-marks'
import {
  getSession,
  listPinnedSessions,
  pinSession,
  unpinSession,
} from '@/lib/sessions/api'
import type { SessionMeta } from '@/lib/sessions/types'
import { usePlacedSessions } from './use-placed-sessions'

export interface ChatPinning {
  /** The engine keeps pins. Without it they are this browser's. */
  available: boolean
  /** The pinned chats, the top one first, without the archived ones. */
  ids: readonly string[]
  /** The same at this moment, before the list is drawn with it. */
  now: () => readonly string[]
  /** Pin a main chat, move its pin, or take it off (`null`): shown at once,
   *  and taken back with the reason in `error` when the engine refuses. */
  set: (id: string, to: PinPlace | null) => Promise<MarkResult>
}

/** An engine that keeps none. */
export const NO_PINNING: ChatPinning = {
  available: false,
  ids: [],
  now: () => [],
  set: async () => ({}),
}

const same = (a: ChatPin, b: ChatPin) =>
  a.at === b.at && a.position === b.position

export const pinMarks = (soon: (run: () => void) => void) =>
  createSessionMarks<ChatPin>({ soon, of: pinIn, same })

/** One change after the other: a place is named by the chat beside it. */
const CALLS = 'pins'

export function useChatPinning({
  pins,
  enabled,
  listReads,
  isArchived,
  archiveVersion,
  beginRead,
  readAgain,
}: {
  pins: SessionMarks<ChatPin>
  enabled: boolean
  listReads: number
  isArchived: (id: string) => boolean
  /** Another number each time a chat was archived or came back. */
  archiveVersion: number
  beginRead: () => (metas: readonly SessionMeta[]) => void
  readAgain: (id: string) => void
}): ChatPinning {
  const available = useKnownChatCapabilities().pins && enabled
  const version = useSyncExternalStore(pins.subscribe, pins.getSnapshot)
  usePlacedSessions({
    enabled: available,
    listReads,
    list: listPinnedSessions,
    marks: pins,
    holds: (id) => !isArchived(id),
    beginRead,
    readAgain,
  })

  const now = useCallback(
    () =>
      inPinOrder(pins.shown())
        .map(([id]) => id)
        .filter((id) => !isArchived(id)),
    [pins, isArchived],
  )

  const set = useCallback(
    (id: string, to: PinPlace | null): Promise<MarkResult> => {
      const before = pins.known(id)
      const wanted = to ? pinAt(id, to, pins.shown(), Date.now()) : undefined
      return pins.ask(
        CALLS,
        new Map([[id, wanted]]),
        async (began) => {
          const meta = to ? await pinSession(id, to) : await unpinSession(id)
          pins.read([meta], began)
        },
        async () => {
          const began = pins.begin()
          const meta = await getSession(id)
          if (!meta) throw new Error('the chat is gone')
          pins.read([meta], began)
        },
        () => {
          const is = pins.known(id)
          if (!to || !is) return !to && !is
          return before === undefined || !same(before, is)
        },
      )
    },
    [pins],
  )

  // Listening keeps `read` below true to what another tab changed.
  browserPins.use()
  // This browser's own pins go below those that are there, in their order.
  useEffect(() => {
    if (!available || listReads === 0) return
    let over = false
    const handOver = async () => {
      if (browserPins.read().length === 0) return
      const began = pins.begin()
      pins.read((await listPinnedSessions()).sessions, began)
      for (const id of browserPins.read()) {
        // Unpinned by the person meanwhile.
        if (over || !browserPins.read().includes(id)) continue
        if (!pins.get(id)) {
          const last = inPinOrder(pins.shown()).at(-1)?.[0]
          const { error } = await set(id, last ? { below: last } : {})
          // It stays here for the next time, but for a chat that is gone.
          if (error !== undefined && (await getSession(id)) !== null) continue
        }
        browserPins.drop(id)
      }
    }
    // Offline or refused: they are still this browser's, and still shown.
    void handOver().catch(() => {})
    return () => {
      over = true
    }
  }, [available, listReads, pins, set])

  // biome-ignore lint/correctness/useExhaustiveDependencies: the two versions say when `now` answers something else.
  const ids = useMemo(
    () => (available ? now() : NO_PINNING.ids),
    [available, now, version, archiveVersion],
  )
  return useMemo(
    () => ({ available, ids, now, set }),
    [available, ids, now, set],
  )
}
