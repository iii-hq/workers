import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  AGENT_OPTIONS_SUFFIXES,
  type AgentOptionsView,
  parseAgentOptions,
} from '@/lib/backend/acp-options'
import { errText } from '@/lib/errors'
import { getIiiClient, type IiiClient } from '@/lib/iii-client'

/** `iii::`, so the delivery spans read as internal and stay out of Traces. */
export const AGENT_OPTIONS_HANDLER = 'iii::console::agent_options'

export type AgentOptionsClient = Pick<
  IiiClient,
  'browserId' | 'call' | 'on' | 'observe' | 'addConnectionStateListener'
>

export interface AgentOptionsHandle {
  view: AgentOptionsView
  /** The changes still out, also those made until it settles; rejects when the worker refused any of them. */
  pending: Promise<void> | null
  error: string | null
  refresh(): void
  pick(id: string, value: string | boolean): void
  reset(): void
}

type Refusal = { err: unknown } | null

/**
 * One chat's changes, sent one after another in the order they were made:
 * also the ones made before the chat moved to another harness, so the last
 * one wins. acp-client refuses one for a harness a started chat has left.
 */
interface Queue {
  /** Settles with the last change: what refused the first of those still out, if any. */
  tail: Promise<Refusal>
}

/** By session: a chat the person left and opened again goes on with its own. */
const queues = new Map<string, Queue>()

/** The connection to one chat's options on one harness; a new one when either changes. */
interface Link {
  client: AgentOptionsClient
  sessionId: string
  harness: string
  alive: boolean
  /** The rev of the last view taken; null takes any (just opened, or back from a drop). */
  floor: number | null
  /** The worker's last view, shown once no change is out. */
  confirmed: AgentOptionsView | null
  queue: Queue
  /** Changes not yet answered; while any is, the person's picks stay shown. */
  out: number
  /** The reads sent, and the newest one answered. */
  reads: number
  answered: number
}

/** Settles once no change of the chat is out, also one made while it waits. */
async function drained(queue: Queue): Promise<void> {
  let waited: Queue['tail'] | null = null
  let refusal: Refusal = null
  while (waited !== queue.tail) {
    waited = queue.tail
    refusal = await waited
  }
  if (refusal) throw refusal.err
}

function withValue(
  view: AgentOptionsView,
  id: string,
  value: string | boolean,
): AgentOptionsView {
  return {
    ...view,
    options: view.options.map((option) =>
      option.id === id ? { ...option, value } : option,
    ),
  }
}

/**
 * An ACP agent's options in one chat: read when the chat opens, when its
 * harness changes and when the connection comes back, and kept current
 * with `on-changed`. Null with no harness, or when the agent lists none and
 * the chat has no pick to reset.
 */
export function useAgentOptions({
  sessionId,
  harness,
  running,
  ready,
  client,
}: {
  sessionId: string | null
  harness: string | null
  /** A turn of the chat runs. */
  running: boolean
  /** The agent can take a turn: it was probed, so its options are known. */
  ready: boolean
  client?: AgentOptionsClient
}): AgentOptionsHandle | null {
  const [view, setView] = useState<AgentOptionsView | null>(null)
  const [pending, setPending] = useState<Promise<void> | null>(null)
  const [error, setError] = useState<string | null>(null)
  const linkRef = useRef<Link | null>(null)

  const take = useCallback((link: Link, raw: unknown) => {
    const next = parseAgentOptions(raw)
    if (!next || !link.alive) return
    if (link.floor !== null && next.rev < link.floor) return
    link.floor = next.rev
    link.confirmed = next
    if (link.out === 0) setView(next)
  }, [])

  const read = useCallback(
    (link: Link) => {
      const nth = ++link.reads
      link.client
        .call(`${link.harness}${AGENT_OPTIONS_SUFFIXES.get}`, {
          session_id: link.sessionId,
        })
        .then(
          (raw) => {
            // Its rev may equal the one of a newer read that answered first.
            if (nth < link.answered) return
            link.answered = nth
            take(link, raw)
          },
          () => {
            // Keeps what it shows; the next reconnect reads again.
          },
        )
    },
    [take],
  )

  useEffect(() => {
    setView(null)
    setPending(null)
    setError(null)
    if (!sessionId || !harness) return
    let link: Link | null = null
    let alive = true
    const cleanups: Array<() => void> = []
    void (async () => {
      let c: AgentOptionsClient
      try {
        c = client ?? (await getIiiClient())
      } catch {
        return
      }
      if (!alive) return
      const queue = queues.get(sessionId) ?? { tail: Promise.resolve(null) }
      queues.set(sessionId, queue)
      const current: Link = {
        client: c,
        sessionId,
        harness,
        alive: true,
        floor: null,
        confirmed: null,
        queue,
        out: 0,
        reads: 0,
        answered: 0,
      }
      link = current
      linkRef.current = current
      cleanups.push(
        c.on(AGENT_OPTIONS_HANDLER, (payload: unknown) => {
          const input = (payload as { input?: { session_id?: unknown } } | null)
            ?.input
          // The handler is shared by every chat this tab observes.
          if (input?.session_id === sessionId) take(current, input)
        }),
      )
      const offObserver = c.observe(
        {
          function_id: `${harness}${AGENT_OPTIONS_SUFFIXES.onChanged}`,
          filters: { 'input.session_id': { $eq: sessionId } },
          // `on-changed` answers nothing: the view is its input.
          capture: ['input'],
        },
        `${AGENT_OPTIONS_HANDLER}::${c.browserId}`,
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
        c.addConnectionStateListener((state) => {
          if (state === 'connected' && !wasConnected) {
            // The worker may have restarted, its rev with it.
            current.floor = null
            read(current)
          }
          wasConnected = state === 'connected'
        }),
      )
      read(current)
    })()
    return () => {
      alive = false
      if (link) link.alive = false
      if (linkRef.current === link) linkRef.current = null
      for (const cleanup of cleanups.splice(0)) cleanup()
    }
  }, [sessionId, harness, client, take, read])

  const change = useCallback(
    (functionSuffix: string, payload: Record<string, unknown>) => {
      const link = linkRef.current
      if (!link) return
      setError(null)
      const { queue } = link
      const first = link.out++ === 0
      queue.tail = queue.tail.then(async (before) => {
        const refusal = first ? null : before
        try {
          take(
            link,
            await link.client.call(`${link.harness}${functionSuffix}`, {
              session_id: link.sessionId,
              ...payload,
            }),
          )
          return refusal
        } catch (err) {
          if (link.alive) setError(errText(err))
          return refusal ?? { err }
        }
      })
      if (first) {
        const pending = drained(queue)
        pending.catch(() => {})
        setPending(pending)
      }
      void queue.tail.then(() => {
        if (--link.out > 0 || !link.alive) return
        setPending(null)
        if (link.confirmed) setView(link.confirmed)
      })
    },
    [take],
  )

  const pick = useCallback(
    (id: string, value: string | boolean) => {
      if (!linkRef.current) return
      setView((shown) => shown && withValue(shown, id, value))
      change(AGENT_OPTIONS_SUFFIXES.set, { id, value })
    },
    [change],
  )
  const reset = useCallback(
    () => change(AGENT_OPTIONS_SUFFIXES.reset, {}),
    [change],
  )
  const refresh = useCallback(() => {
    if (linkRef.current) read(linkRef.current)
  }, [read])

  // An agent installed or signed in, or a first read that failed, while the
  // chat was open.
  const was = useRef({ running, ready })
  useEffect(() => {
    const ended = was.current.running && !running
    const gotReady = !was.current.ready && ready
    was.current = { running, ready }
    if ((ended || gotReady) && !view?.options.length) refresh()
  }, [running, ready, view, refresh])

  return useMemo(
    () =>
      harness && view && (view.options.length > 0 || view.chosen)
        ? { view, pending, error, refresh, pick, reset }
        : null,
    [harness, view, pending, error, refresh, pick, reset],
  )
}
