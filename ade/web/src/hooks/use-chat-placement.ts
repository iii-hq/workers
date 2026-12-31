/**
 * Where the person put their chats, as the engine keeps it (`session::snooze`,
 * `session::groups`, `session::pin`): what this client knows of it, the reads that find what
 * stands past the end of the list, and the calls. The conversations carry it as
 * fields (`snoozed`, `chatGroup`), so an event from any device shows at once.
 */
import {
  useCallback,
  useEffect,
  useMemo,
  useState,
  useSyncExternalStore,
} from 'react'
import {
  listNeedsYou,
  subscribeWakesSnoozed,
  wakesSnoozed,
} from '@/lib/backend/needs-you'
import { createBurst } from '@/lib/burst'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import { type ChatSettled, settledIn } from '@/lib/chat-settled'
import {
  type ChatSnooze,
  endWakes,
  snoozeHolds,
  snoozeIn,
} from '@/lib/chat-snooze'
import { getIiiClient } from '@/lib/iii-client'
import { joinedCopies } from '@/lib/joined-copies'
import { createSessionMarks, type MarkResult } from '@/lib/session-marks'
import {
  getSession,
  listSettledSessions,
  listSnoozedSessions,
  setSessionSettled,
  snoozeSession,
  unsnoozeSession,
} from '@/lib/sessions/api'
import type {
  MetaUpdatedEvent,
  SessionMeta,
  StatusChangedEvent,
} from '@/lib/sessions/types'
import type { Conversation } from '@/types/chat'
import { groupMarks, useChatGrouping } from './use-chat-grouping'
import { pinMarks, useChatPinning } from './use-chat-pinning'
import { readMarks } from './use-chat-reading'
import { usePlacedSessions } from './use-placed-sessions'

type Burst = ReturnType<typeof createBurst>

/** Asleep until then, for good (`{}`), or awake (`null`). */
export type SnoozeWish = { until?: number } | null

export interface ChatSnoozing {
  /** The engine keeps snoozes. */
  available: boolean
  /** Put a main chat to sleep or wake it: shown at once, and taken back with
   *  the reason in `error` when the engine refuses. */
  set: (id: string, to: SnoozeWish) => Promise<MarkResult>
  /** The snooze it has at this moment, before the list is drawn with it. */
  now: (id: string) => ChatSnooze | undefined
}

/** An engine that keeps none. */
export const NO_SNOOZING: ChatSnoozing = {
  available: false,
  set: async () => ({}),
  now: () => undefined,
}

export interface ChatSettling {
  /** The engine keeps which chats are settled. */
  available: boolean
  /** Settle a main chat or open it again: shown at once, and taken back with
   *  the reason in `error` when the engine refuses. */
  set: (id: string, to: boolean) => Promise<MarkResult>
  /** Since when it is settled, before the list is drawn with it. */
  now: (id: string) => ChatSettled | undefined
}

/** An engine that settles none. */
export const NO_SETTLING: ChatSettling = {
  available: false,
  set: async () => ({}),
  now: () => undefined,
}

const settledMarks = (soon: Burst) =>
  createSessionMarks<ChatSettled>({
    soon,
    of: settledIn,
    same: (a, b) => a.at === b.at,
  })

const snoozeMarks = (soon: Burst) =>
  createSessionMarks<ChatSnooze>({
    soon,
    of: snoozeIn,
    same: (a, b) => a.at === b.at && a.until === b.until,
  })

/**
 * What the conversation store tells: every read of sessions, every event. One
 * object for the store's life, so it can be used above the hook below.
 */
export function createChatPlaces() {
  const soon = createBurst()
  const settles = settledMarks(soon)
  const snoozes = snoozeMarks(soon)
  const groups = groupMarks(soon)
  const reads = readMarks(soon)
  const pins = pinMarks(soon)
  return {
    /** Do it together with what the last events changed. */
    soon,
    settles,
    snoozes,
    groups,
    reads,
    pins,
    /** A read of sessions begins; what comes back is told with their records. */
    beginRead() {
      const kinds = [settles, snoozes, groups, reads, pins]
      const began = kinds.map((marks) => marks.begin())
      return (metas: readonly SessionMeta[]) => {
        kinds.forEach((marks, at) => {
          marks.read(metas, began[at])
        })
      }
    },
    /** `false`: the session has to be read, events of one moment disagree. */
    heard({ session_id, metadata, timestamp }: MetaUpdatedEvent): boolean {
      const agree = [settles, snoozes, groups, reads, pins].map((marks) =>
        marks.heard(session_id, metadata, timestamp),
      )
      return agree.every(Boolean)
    },
    forget(id: string) {
      settles.forget(id)
      snoozes.forget(id)
      groups.forget(id)
      reads.forget(id)
      pins.forget(id)
    },
  }
}

const withSnooze = joinedCopies<ChatSnooze | undefined>((c, snoozed) => ({
  ...c,
  snoozed,
}))

const withSettled = joinedCopies<ChatSettled | undefined>((c, settled) => ({
  ...c,
  settled,
}))

export function useChatPlacement({
  places: { settles, snoozes, groups, pins },
  enabled,
  listReads,
  isArchived,
  archiveVersion,
  beginRead,
  readAgain,
}: {
  places: ReturnType<typeof createChatPlaces>
  /** There is an engine behind the list. */
  enabled: boolean
  /** How often the list was read from its top. */
  listReads: number
  isArchived: (id: string) => boolean
  /** Another number each time a chat was archived or came back. */
  archiveVersion: number
  beginRead: () => (metas: readonly SessionMeta[]) => void
  readAgain: (id: string) => void
}) {
  // A harness that wakes nobody would let one that asks sleep on for good.
  const { settle, snooze, needsYou } = useKnownChatCapabilities()
  const possible = snooze && needsYou && enabled
  const wakes = useSyncExternalStore(subscribeWakesSnoozed, wakesSnoozed)
  const available = possible && wakes === true
  // biome-ignore lint/correctness/useExhaustiveDependencies: each time the list is read, the harness may be another one.
  useEffect(() => {
    // A chat list keeps asking while it shows, and tries a failed read again.
    // This is for the pages without one, where a sleeping chat rings no more.
    if (possible)
      void getIiiClient()
        .then(listNeedsYou)
        .catch(() => {})
  }, [possible, listReads])
  const version = useSyncExternalStore(snoozes.subscribe, snoozes.getSnapshot)
  usePlacedSessions({
    enabled: available,
    listReads,
    list: listSnoozedSessions,
    marks: snoozes,
    holds: (id, snooze) => snoozeHolds(snooze, Date.now()) && !isArchived(id),
    beginRead,
    readAgain,
  })

  const set = useCallback(
    (id: string, to: SnoozeWish): Promise<MarkResult> => {
      const look = async () => {
        const began = snoozes.begin()
        const meta = await getSession(id)
        if (!meta) throw new Error('the chat is gone')
        snoozes.read([meta], began)
      }
      return snoozes.ask(
        id,
        new Map([[id, to ? { at: Date.now(), ...to } : undefined]]),
        async (began) => {
          const meta = to
            ? await snoozeSession(id, to.until)
            : await unsnoozeSession(id)
          const written = snoozeIn(meta.metadata)
          // The engine dates a snooze as its event is dated.
          if (to && written) snoozes.heard(id, meta.metadata, written.at)
          else snoozes.read([meta], began)
        },
        look,
        () => {
          const now = snoozes.known(id)
          return to
            ? now !== undefined && now.until === to.until
            : now === undefined
        },
      )
    },
    [snoozes],
  )

  const canSettle = settle && enabled
  const settledVersion = useSyncExternalStore(
    settles.subscribe,
    settles.getSnapshot,
  )
  usePlacedSessions({
    enabled: canSettle,
    listReads,
    list: listSettledSessions,
    marks: settles,
    holds: (id) => !isArchived(id),
    beginRead,
    readAgain,
  })
  const setSettled = useCallback(
    (id: string, to: boolean): Promise<MarkResult> =>
      settles.ask(
        id,
        new Map([[id, to ? { at: Date.now() } : undefined]]),
        async (began) => {
          const meta = await setSessionSettled(id, to)
          const written = settledIn(meta.metadata)
          if (to && written) settles.heard(id, meta.metadata, written.at)
          else settles.read([meta], began)
        },
        async () => {
          const began = settles.begin()
          const meta = await getSession(id)
          if (!meta) throw new Error('the chat is gone')
          settles.read([meta], began)
        },
        () => (settles.known(id) !== undefined) === to,
      ),
    [settles],
  )
  const settling = useMemo<ChatSettling>(
    () => ({
      available: canSettle,
      set: setSettled,
      now: (id) => (canSettle ? settles.get(id) : undefined),
    }),
    [canSettle, setSettled, settles],
  )

  const { grouping, grouped } = useChatGrouping({
    groups,
    enabled,
    listReads,
    isArchived,
    beginRead,
    readAgain,
  })

  const pinning = useChatPinning({
    pins,
    enabled,
    listReads,
    isArchived,
    archiveVersion,
    beginRead,
    readAgain,
  })

  /** The same list and rows, each chat with its place where it has one. */
  const slept = useCallback(
    (list: Conversation[]): Conversation[] => {
      void version
      if (!available) return list
      let changed = false
      const next = list.map((c) => {
        const snoozed = snoozes.get(c.id)
        if (snoozed === undefined && c.snoozed === undefined) return c
        changed = true
        return withSnooze(c, snoozed)
      })
      return changed ? next : list
    },
    [available, snoozes, version],
  )
  const done = useCallback(
    (list: Conversation[]): Conversation[] => {
      void settledVersion
      if (!canSettle) return list
      let changed = false
      const next = list.map((c) => {
        const settled = settles.get(c.id)
        if (settled === c.settled) return c
        changed = true
        return withSettled(c, settled)
      })
      return changed ? next : list
    },
    [canSettle, settles, settledVersion],
  )
  const placed = useCallback(
    (list: Conversation[]) => done(grouped(slept(list))),
    [done, grouped, slept],
  )
  const now = useCallback(
    (id: string) => (available ? snoozes.get(id) : undefined),
    [available, snoozes],
  )
  const snoozing = useMemo<ChatSnoozing>(
    () => ({ available, set, now }),
    [available, set, now],
  )
  /** Whether the chat sleeps on although its turn ended: nobody is told. */
  const sleepsThrough = useCallback(
    ({ session_id, status, status_reason }: StatusChangedEvent) =>
      snoozeHolds(now(session_id), Date.now()) &&
      !endWakes({ status, statusReason: status_reason }),
    [now],
  )
  return { settling, snoozing, grouping, pinning, placed, sleepsThrough }
}

/** One for as long as the store lives. */
export function useChatPlaces() {
  const [places] = useState(createChatPlaces)
  return places
}
