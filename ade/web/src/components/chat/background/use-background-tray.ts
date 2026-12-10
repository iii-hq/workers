import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { errText } from '@/lib/errors'
import { functionRegistered } from '@/lib/function-presence'
import { getIiiClient, type IiiClient } from '@/lib/iii-client'
import {
  appendEvents,
  BACKGROUND_LIST_FN,
  BACKGROUND_ON_CHANGED_FN,
  BACKGROUND_READ_FN,
  BACKGROUND_STOP_FN,
  type BackgroundItem,
  type BackgroundNotice,
  isLive,
  type MonitorEvent,
  mergeListed,
  parseBackgroundList,
  parseBackgroundNotice,
  parseMonitorRead,
  parseShellRead,
  type ShellRead,
  upsertItem,
} from './background-items'

/** `iii::`, so the delivery spans read as internal and stay out of Traces. */
export const BACKGROUND_HANDLER = 'iii::console::acp_background'

export type BackgroundClient = Pick<
  IiiClient,
  'browserId' | 'call' | 'on' | 'observe' | 'addConnectionStateListener'
>

export interface BackgroundTrayDeps {
  getClient: () => Promise<BackgroundClient>
  /** Whether acp-client serves the background functions (an older one does not). */
  registered: (functionId: string) => Promise<boolean>
}

const DEFAULT_DEPS: BackgroundTrayDeps = {
  getClient: getIiiClient,
  registered: functionRegistered,
}

export interface BackgroundTray {
  /** acp-client follows this conversation's background work. */
  available: boolean
  /** Every item this tab knows, the old ones too (for the chips), oldest first. */
  items: readonly BackgroundItem[]
  byToolCallId: ReadonlyMap<string, BackgroundItem>
  /** A monitor's events so far (the last 500). */
  events: (id: string) => readonly MonitorEvent[]
  /** Why the last stop of `id` failed, until it is asked again. */
  stopError: (id: string) => string | undefined
  /** Asks the agent to stop `id` (D7): "Stopping…" until it ends. */
  stop: (id: string) => Promise<void>
  /** A shell's output from `after` (default: its last 64 KiB). */
  readShell: (id: string, after?: number) => Promise<ShellRead>
  /** The item whose output or feed is open. */
  viewing: string | null
  openView: (id: string) => void
  closeView: () => void
}

const NO_EVENTS: readonly MonitorEvent[] = []
const EMPTY_ITEMS: readonly BackgroundItem[] = []

interface State {
  sessionId: string | null
  available: boolean
  items: readonly BackgroundItem[]
  events: Readonly<Record<string, readonly MonitorEvent[]>>
  stopErrors: Readonly<Record<string, string>>
}

function initial(sessionId: string | null): State {
  return {
    sessionId,
    available: false,
    items: EMPTY_ITEMS,
    events: {},
    stopErrors: {},
  }
}

/**
 * The background shells and monitors of one conversation, live: `list`
 * once (with `all`, so a chip on an old call still reads its outcome), then
 * every `on-changed` notice for the session, and `list` again after a
 * reconnect. Inert (`available: false`) unless `enabled` and acp-client
 * registers `acp-client::background::list`.
 */
export function useBackgroundTray({
  sessionId,
  enabled,
  deps = DEFAULT_DEPS,
}: {
  sessionId: string | null | undefined
  enabled: boolean
  deps?: BackgroundTrayDeps
}): BackgroundTray {
  const active = enabled && !!sessionId
  const session = active ? (sessionId as string) : null
  const [state, setState] = useState<State>(() => initial(session))
  const [viewing, setViewing] = useState<string | null>(null)
  const clientRef = useRef<BackgroundClient | null>(null)
  const depsRef = useRef(deps)
  depsRef.current = deps

  // Another conversation starts from nothing.
  if (state.sessionId !== session) {
    setState(initial(session))
    if (viewing !== null) setViewing(null)
  }

  useEffect(() => {
    if (!session) return
    let disposed = false
    const cleanups: Array<() => void> = []
    // Ids a notice changed since the pending `list` was asked for.
    let noticedSince: Set<string> | null = null
    // Monitors whose events were read once; the notices carry the rest.
    const eventsRead = new Set<string>()

    const update = (fn: (prev: State) => State) => {
      if (disposed) return
      setState((prev) => (prev.sessionId === session ? fn(prev) : prev))
    }

    // The last event `seq` this tab holds per monitor, to spot a gap.
    const lastSeq = new Map<string, number>()
    const addEvents = (id: string, events: readonly MonitorEvent[]) => {
      if (events.length === 0) return
      const tail = events[events.length - 1].seq
      lastSeq.set(id, Math.max(lastSeq.get(id) ?? 0, tail))
      update((prev) => ({
        ...prev,
        events: {
          ...prev.events,
          [id]: appendEvents(prev.events[id] ?? NO_EVENTS, events),
        },
      }))
    }

    const readEvents = async (
      client: BackgroundClient,
      id: string,
      after = 0,
    ) => {
      try {
        const answer = parseMonitorRead(
          await client.call(BACKGROUND_READ_FN, {
            session_id: session,
            id,
            after,
          }),
        )
        if (answer) addEvents(id, answer.events)
      } catch {
        // An item from before the worker's last start has no events to read.
      }
    }

    const onNotice = (notice: BackgroundNotice) => {
      const { item } = notice
      noticedSince?.add(item.id)
      const client = clientRef.current
      update((prev) => ({
        ...prev,
        items: upsertItem(prev.items, item),
        stopErrors: notice.stopError
          ? { ...prev.stopErrors, [item.id]: notice.stopError }
          : prev.stopErrors,
      }))
      if (item.kind !== 'monitor' || !client) return
      if (!eventsRead.has(item.id)) {
        // The first sight of a monitor: its whole feed, this notice's too.
        eventsRead.add(item.id)
        void readEvents(client, item.id)
        return
      }
      const events = notice.events ?? []
      if (events.length === 0) return
      const last = lastSeq.get(item.id) ?? 0
      // A gap (a notice missed, or a burst cut to 20): read it first.
      if (events[0].seq > last + 1) void readEvents(client, item.id, last)
      addEvents(item.id, events)
    }

    const list = async (client: BackgroundClient) => {
      noticedSince = new Set()
      const asked = noticedSince
      let listed: BackgroundItem[]
      try {
        listed = parseBackgroundList(
          await client.call(BACKGROUND_LIST_FN, {
            session_id: session,
            all: true,
          }),
        )
      } catch {
        return
      } finally {
        if (noticedSince === asked) noticedSince = null
      }
      update((prev) => ({
        ...prev,
        items: mergeListed(prev.items, listed, asked),
      }))
      for (const item of listed) {
        if (item.kind !== 'monitor' || eventsRead.has(item.id)) continue
        eventsRead.add(item.id)
        void readEvents(client, item.id)
      }
    }

    void (async () => {
      const { getClient, registered } = depsRef.current
      let client: BackgroundClient
      try {
        if (!(await registered(BACKGROUND_LIST_FN))) return
        client = await getClient()
      } catch {
        return
      }
      if (disposed) return
      clientRef.current = client
      // Observe before the first list, so nothing added in between is lost.
      const off = client.on(BACKGROUND_HANDLER, (payload: unknown) => {
        const notice = parseBackgroundNotice(payload)
        // The handler is shared by every conversation this tab observes.
        if (notice && notice.sessionId === session) onNotice(notice)
      })
      cleanups.push(off)
      const offObserver = client.observe(
        {
          function_id: BACKGROUND_ON_CHANGED_FN,
          filters: { 'input.session_id': { $eq: session } },
        },
        `${BACKGROUND_HANDLER}::${client.browserId}`,
      )
      cleanups.push(() => {
        try {
          offObserver()
        } catch {
          // The SDK is already disposed.
        }
      })
      let wasConnected = true
      cleanups.push(
        client.addConnectionStateListener((connection) => {
          if (connection === 'connected' && !wasConnected) void list(client)
          wasConnected = connection === 'connected'
        }),
      )
      update((prev) => ({ ...prev, available: true }))
      await list(client)
    })()

    return () => {
      disposed = true
      clientRef.current = null
      for (const cleanup of cleanups.splice(0)) cleanup()
    }
  }, [session])

  const stop = useCallback(
    async (id: string) => {
      const client = clientRef.current
      if (!client || !session) return
      setState((prev) => {
        if (!(id in prev.stopErrors)) return prev
        const stopErrors = { ...prev.stopErrors }
        delete stopErrors[id]
        return { ...prev, stopErrors }
      })
      try {
        await client.call(BACKGROUND_STOP_FN, { session_id: session, id })
        // "Stopping…" at once; the end comes as a `state` notice.
        setState((prev) => {
          const item = prev.items.find((i) => i.id === id)
          if (!item || !isLive(item) || item.state === 'stopping') return prev
          return {
            ...prev,
            items: upsertItem(prev.items, { ...item, state: 'stopping' }),
          }
        })
      } catch (err) {
        setState((prev) => ({
          ...prev,
          stopErrors: { ...prev.stopErrors, [id]: errText(err) },
        }))
      }
    },
    [session],
  )

  const readShell = useCallback(
    async (id: string, after?: number): Promise<ShellRead> => {
      const client = clientRef.current
      if (!client || !session) throw new Error('not connected')
      const payload: Record<string, unknown> = { session_id: session, id }
      if (after !== undefined) {
        payload.after = after
        payload.limit = 262_144
      }
      const answer = parseShellRead(
        await client.call(BACKGROUND_READ_FN, payload),
      )
      if (!answer) throw new Error('The output could not be read.')
      return answer
    },
    [session],
  )

  const items = state.sessionId === session ? state.items : EMPTY_ITEMS
  const byToolCallId = useMemo(() => {
    const map = new Map<string, BackgroundItem>()
    for (const item of items) map.set(item.toolCallId, item)
    return map
  }, [items])
  const events = useCallback(
    (id: string) => state.events[id] ?? NO_EVENTS,
    [state.events],
  )
  const stopError = useCallback(
    (id: string) => state.stopErrors[id],
    [state.stopErrors],
  )
  const openView = useCallback((id: string) => setViewing(id), [])
  const closeView = useCallback(() => setViewing(null), [])

  return {
    available: state.available && state.sessionId === session,
    items,
    byToolCallId,
    events,
    stopError,
    stop,
    readShell,
    viewing,
    openView,
    closeView,
  }
}
