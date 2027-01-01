/**
 * Where the person put their chats, as the engine keeps it (`session::snooze`):
 * what this client knows of it, the reads that find what stands past the end of
 * the list, and the calls. The conversations carry it as fields
 * (`Conversation.snoozed`), so an event from any device shows at once.
 */
import {
  useCallback,
  useEffect,
  useMemo,
  useState,
  useSyncExternalStore,
} from 'react'
import {
  canReadLimits,
  carriesOnByItself,
  limitBells,
  limitRecord,
  useLimitWatch,
} from '@/hooks/use-limit-waits'
import {
  listNeedsYou,
  subscribeWakesSnoozed,
  wakesSnoozed,
} from '@/lib/backend/needs-you'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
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
  listSnoozedSessions,
  snoozeSession,
  unsnoozeSession,
} from '@/lib/sessions/api'
import type {
  MetaUpdatedEvent,
  SessionMeta,
  StatusChangedEvent,
} from '@/lib/sessions/types'
import { isLimited, statusFailureOf } from '@/lib/status-failure'
import type { Conversation } from '@/types/chat'
import { usePlacedSessions } from './use-placed-sessions'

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

const snoozeMarks = () =>
  createSessionMarks<ChatSnooze>({
    of: snoozeIn,
    same: (a, b) => a.at === b.at && a.until === b.until,
  })

/**
 * What the conversation store tells: every read of sessions, every event. One
 * object for the store's life, so it can be used above the hook below.
 */
export function createChatPlaces() {
  const snoozes = snoozeMarks()
  return {
    snoozes,
    /** A read of sessions begins; what comes back is told with their records. */
    beginRead() {
      const began = snoozes.begin()
      return (metas: readonly SessionMeta[]) => snoozes.read(metas, began)
    },
    /** `false`: the session has to be read, events of one moment disagree. */
    heard: ({ session_id, metadata, timestamp }: MetaUpdatedEvent) =>
      snoozes.heard(session_id, metadata, timestamp),
    forget(id: string) {
      limitBells.forget(id)
      snoozes.forget(id)
    },
  }
}

const withSnooze = joinedCopies<ChatSnooze | undefined>((c, snoozed) => ({
  ...c,
  snoozed,
}))

export function useChatPlacement({
  places: { snoozes },
  enabled,
  listReads,
  isArchived,
  beginRead,
  readAgain,
}: {
  places: ReturnType<typeof createChatPlaces>
  /** There is an engine behind the list. */
  enabled: boolean
  /** How often the list was read from its top. */
  listReads: number
  isArchived: (id: string) => boolean
  beginRead: () => (metas: readonly SessionMeta[]) => void
  readAgain: (id: string) => void
}) {
  // A harness that wakes nobody would let one that asks sleep on for good.
  const { snooze, needsYou } = useKnownChatCapabilities()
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
  // The bell rings on pages without a chat list too.
  useLimitWatch(available)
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

  /** The same list and rows, each chat with its place where it has one. */
  const placed = useCallback(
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
  const now = useCallback(
    (id: string) => (available ? snoozes.get(id) : undefined),
    [available, snoozes],
  )
  const snoozing = useMemo<ChatSnoozing>(
    () => ({ available, set, now }),
    [available, set, now],
  )
  /** Only a confirmed retry keeps a failure quiet. Keep the original bell
   * until the harness reports the outcome for this turn. */
  const sleepsThrough = useCallback(
    (event: StatusChangedEvent, ring: () => void) => {
      const { session_id: id, status, status_reason, status_failure } = event
      const asleep = snoozeHolds(now(id), Date.now())
      const wait = limitRecord(id)
      limitBells.status(event, wait, asleep)
      if (!asleep) return false
      if (
        isLimited({ status, statusFailure: statusFailureOf(status_failure) })
      ) {
        if (event.previous_status === 'working')
          limitBells.hold(event, wait, canReadLimits(), () => {
            if (!isArchived(id)) ring()
          })
        return true
      }
      return (
        (status === 'error' && carriesOnByItself(id)) ||
        !endWakes({ status, statusReason: status_reason })
      )
    },
    [now, isArchived],
  )
  return { snoozing, placed, sleepsThrough }
}

/** One for as long as the store lives. */
export function useChatPlaces() {
  const [places] = useState(createChatPlaces)
  return places
}
