import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  AGENT_OPTIONS_SUFFIXES,
  type AgentOptionsView,
  parseAgentOptions,
  requestsRule,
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
  error: string | null
  refresh(): void
  /** `modelValue` is the value as the model's option has it (`modelOption`). */
  pick(id: string, value: string | boolean, modelValue?: string | boolean): void
  reset(): void
}

/** A refused change: its harness, its option (none for a reset), and the view it was made in. */
type Refusal = { harness: string; id: unknown; err: unknown; link: object }

/**
 * The last change out of each chat, by session; none once it is answered. One
 * goes out after another in the order the person made them, also when they
 * left the chat and came back, or moved it to another harness meanwhile:
 * the last one wins. acp-client refuses one for a harness a started chat has
 * left.
 */
const tails = new Map<string, Promise<Refusal[]>>()

/** The refusals of the changes that were out, once none is. */
async function drained(sessionId: string): Promise<Refusal[]> {
  let refusals: Refusal[] = []
  for (let tail = tails.get(sessionId); tail; tail = tails.get(sessionId))
    refusals = await tail
  return refusals
}

/**
 * Settles once no change of the chat is out, also one made meanwhile; rejects
 * when one for `harness` was refused. Null with none out.
 */
export function optionChanges(
  sessionId: string,
  harness?: string,
): Promise<void> | null {
  if (!tails.has(sessionId)) return null
  return drained(sessionId).then((refusals) => {
    const refusal = refusals.find((r) => r.harness === harness)
    if (refusal) throw refusal.err
  })
}

/** The connection to one chat's options on one harness; a new one when either changes. */
interface Link {
  client: AgentOptionsClient
  sessionId: string
  harness: string
  alive: boolean
  /** The model picked in the composer, whose options are asked for. */
  model: string | null
  /** The worker answers for the model asked; else `on-changed` is all it has. */
  answersForModel: boolean
  /** The rev of the last view taken; null takes any (just opened, or back from a drop). */
  floor: number | null
  /** The worker's last view, shown once no change is out. */
  confirmed: AgentOptionsView | null
  /** Changes not yet answered; while any is, the person's picks stay shown. */
  out: number
  /** The options the person changed since the chat opened; `undefined` is a reset. */
  changed: Set<unknown>
  /** The reads sent, and the newest one answered. */
  reads: number
  answered: number
}

/**
 * Whether what was refused can still be tried again. Not once the picked model
 * lists its options and this one isn't among them: it would stay for good.
 */
function canRetry(view: AgentOptionsView | null, id: unknown): boolean {
  return (
    id === undefined ||
    view?.model === undefined ||
    view.options.some((option) => option.id === id)
  )
}

function withValue(
  view: AgentOptionsView,
  id: string,
  value: string | boolean,
  modelValue: string | boolean | null,
): AgentOptionsView {
  return {
    ...view,
    options: view.options.map((option) =>
      option.id !== id
        ? option
        : {
            ...option,
            value,
            ...(option.modelOption
              ? { modelOption: { ...option.modelOption, value: modelValue } }
              : {}),
          },
    ),
  }
}

/**
 * An ACP agent's options in one chat: read when the chat opens, when its
 * harness changes and when the connection comes back, and kept current
 * with `on-changed`. Null with no harness, or when the agent lists none and
 * the chat's permission mode decides its requests.
 */
export function useAgentOptions({
  sessionId,
  harness,
  model = null,
  running,
  ready,
  client,
}: {
  sessionId: string | null
  harness: string | null
  /** The model picked in the composer, as a send names it. */
  model?: string | null
  /** A turn of the chat runs. */
  running: boolean
  /** The agent can take a turn: it was probed, so its options are known. */
  ready: boolean
  client?: AgentOptionsClient
}): AgentOptionsHandle | null {
  const [view, setView] = useState<AgentOptionsView | null>(null)
  // What the person was refused, by option (none for a reset): each stays
  // until that option is changed again.
  const [errors, setErrors] = useState<Array<{ id: unknown; text: string }>>([])
  const error = useMemo(
    () => [...new Set(errors.map((e) => e.text))].join(' ') || null,
    [errors],
  )
  const linkRef = useRef<Link | null>(null)

  const take = useCallback((link: Link, raw: unknown) => {
    const next = parseAgentOptions(raw)
    if (!next || !link.alive) return
    if (next.model !== undefined) {
      link.answersForModel = true
      // Of the model before: the one picked since is being asked for.
      if (next.model !== link.model) return
    }
    if (link.floor !== null && next.rev < link.floor) return
    link.floor = next.rev
    link.confirmed = next
    setErrors((shown) => {
      const left = shown.filter(({ id }) => canRetry(next, id))
      return left.length === shown.length ? shown : left
    })
    if (link.out === 0) setView(next)
  }, [])

  const read = useCallback(
    (link: Link) => {
      const nth = ++link.reads
      link.client
        .call(`${link.harness}${AGENT_OPTIONS_SUFFIXES.get}`, {
          session_id: link.sessionId,
          ...(link.model ? { model: link.model } : {}),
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

  // Another model has other options. Asked each time: whether the worker knows
  // of models shows only in an answer to one that names a model.
  const picked = useRef(model)
  useEffect(() => {
    picked.current = model
    const link = linkRef.current
    if (!link || link.model === model) return
    link.model = model
    read(link)
  }, [model, read])

  useEffect(() => {
    setView(null)
    setErrors([])
    if (!sessionId || !harness) return
    let link: Link | null = null
    let alive = true
    // Those made before the person left the chat and came back, but for
    // the options they changed again since: told beside what this view
    // was refused.
    void drained(sessionId).then((refusals) => {
      if (!alive || link?.changed.has(undefined)) return
      const told = refusals
        .filter((r) => r.harness === harness && r.link !== link)
        .filter((r) => !link?.changed.has(r.id))
        .filter((r) => canRetry(link?.confirmed ?? null, r.id))
        .map((r) => ({ id: r.id, text: errText(r.err) }))
      if (told.length > 0) setErrors((shown) => [...shown, ...told])
    })
    const cleanups: Array<() => void> = []
    void (async () => {
      let c: AgentOptionsClient
      try {
        c = client ?? (await getIiiClient())
      } catch {
        return
      }
      if (!alive) return
      const current: Link = {
        client: c,
        sessionId,
        harness,
        model: picked.current,
        answersForModel: false,
        alive: true,
        floor: null,
        confirmed: null,
        out: 0,
        changed: new Set(),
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
          if (input?.session_id !== sessionId) return
          // It brings the last list seen of the agent. For a worker that
          // knows of models that is only a sign to ask for this one's.
          if (!current.answersForModel) take(current, input)
          if (current.model || current.answersForModel) read(current)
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
      const { id } = payload
      const { model } = link
      // A reset replaces what was said of every option.
      const others = (shown: typeof errors) =>
        id === undefined ? [] : shown.filter((e) => e.id !== id)
      setErrors(others)
      link.changed.add(id)
      link.out++
      const earlier = tails.get(link.sessionId) ?? Promise.resolve([])
      const tail = earlier.then(async (before): Promise<Refusal[]> => {
        // This change replaces what was refused of its option before.
        const refusals = before.filter(
          (r) => r.harness === link.harness && id !== undefined && r.id !== id,
        )
        try {
          take(
            link,
            await link.client.call(`${link.harness}${functionSuffix}`, {
              session_id: link.sessionId,
              ...payload,
              ...(model ? { model } : {}),
            }),
          )
          if (link.alive) setErrors(others)
          return refusals
        } catch (err) {
          const text = errText(err)
          // It may arrive after another model was picked, and its list read.
          const told = canRetry(link.confirmed, id) ? [{ id, text }] : []
          if (link.alive) setErrors((shown) => [...others(shown), ...told])
          return [...refusals, { harness: link.harness, id, err, link }]
        }
      })
      tails.set(link.sessionId, tail)
      void tail.then(() => {
        if (tails.get(link.sessionId) === tail) tails.delete(link.sessionId)
        if (--link.out > 0 || !link.alive) return
        if (link.confirmed) setView(link.confirmed)
      })
    },
    [take],
  )

  const pick = useCallback(
    (id: string, value: string | boolean, modelValue?: string | boolean) => {
      if (!linkRef.current) return
      setView(
        (shown) => shown && withValue(shown, id, value, modelValue ?? null),
      )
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
    // An agent may learn a model's options only in its first turn with it, and
    // a read of them may have failed while it was away.
    const asks = linkRef.current?.model || !view?.options.length
    if ((ended || gotReady) && asks) refresh()
  }, [running, ready, view, refresh])

  return useMemo(
    () =>
      harness &&
      view &&
      (view.options.length > 0 || view.chosen || requestsRule(view) !== null)
        ? { view, error, refresh, pick, reset }
        : null,
    [harness, view, error, refresh, pick, reset],
  )
}
