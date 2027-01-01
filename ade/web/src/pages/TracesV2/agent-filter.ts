/**
 * A chat's own Traces, between the person who uses them and the agent that may
 * filter them (`lib/traces-ask.ts`).
 *
 * The person's own state is put aside while the agent's is on and comes back
 * with one click. Nothing changes under somebody's hands: in a panel that is
 * being used, or once its person changed or turned down what an agent
 * filtered, the next filter is only offered.
 */

import { parseTracesViewState, type TracesViewState } from '@iii-dev/traces-ui'
import {
  type RefObject,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import { readPanelState, writePanelState } from '@/lib/panel-state'
import {
  changedByHand,
  opensOnly,
  parseTracesFilter,
  TracesAsksContext,
  type TracesFilter,
  tracesStateFor,
  whatIsLeft,
} from '@/lib/traces-ask'

const PAGE = 'traces'
/** On a phone nothing is hovered, and scrolling gives nothing the focus: for
 *  this long after a touch or a scroll the panel counts as being used. */
const STILL_USED_MS = 10_000

interface AgentPart {
  /** The newest filter this window has shown or offered. */
  seen: string
  /** From when a filter is put on until the person goes on from there, or
   *  back to their own. */
  on?: {
    /** What is left of it; nothing once the person took it all off. */
    filter: TracesFilter
    /** How Traces stands with it. */
    state: TracesViewState
    /** It only opened a trace, over the person's own list. */
    listIsOwn?: true
  }
  offered?: true
}

/** The person's own state, with the agent's part in it: so the two are never
 *  of different moments, and a console that doesn't know the part shows the
 *  person's own. */
interface Kept {
  own?: TracesViewState
  agent?: AgentPart
}

function parseKept(value: unknown): Kept | undefined {
  if (!value || typeof value !== 'object') return undefined
  const own = parseTracesViewState(value)
  const agent = parseAgentPart((value as { agent?: unknown }).agent)
  return own || agent ? { own, agent } : undefined
}

function parseAgentPart(value: unknown): AgentPart | undefined {
  if (!value || typeof value !== 'object') return undefined
  const { seen, on, offered } = value as Record<string, unknown>
  if (typeof seen !== 'string') return undefined
  const kept = (on ?? {}) as Record<string, unknown>
  const filter = isOff(kept.filter) ? {} : parseTracesFilter(kept.filter)
  const state = parseTracesViewState(kept.state)
  const listIsOwn = kept.listIsOwn === true ? { listIsOwn: true as const } : {}
  return {
    seen,
    ...(filter && state ? { on: { filter, state, ...listIsOwn } } : {}),
    ...(offered === true ? { offered } : {}),
  }
}

const isOff = (filter: unknown) => JSON.stringify(filter) === '{}'

/** Chats whose person changed one or turned it down: from then on, only offers.
 *  By itself, so that every window of this browser knows at once. */
const ASK_FIRST = 'traces-ask-first'
const asksFirst = (chatId: string) =>
  readPanelState(ASK_FIRST, chatId, (value) => value === true || undefined) ===
  true

const onVisibility = (changed: () => void) => {
  document.addEventListener('visibilitychange', changed)
  return () => document.removeEventListener('visibilitychange', changed)
}

export function useAgentFilter(
  chatId: string | null,
  /** The panel is on screen. */
  visible: boolean,
  /** Everything the panel shows. */
  root: RefObject<HTMLElement | null>,
) {
  const { byChat, drop } = useContext(TracesAsksContext)
  const ask = chatId === null ? undefined : byChat[chatId]
  const windowShown = useSyncExternalStore(
    onVisibility,
    () => document.visibilityState !== 'hidden',
  )
  const [kept, setKept] = useState<Kept>(
    () => readPanelState(PAGE, chatId, parseKept) ?? {},
  )
  const keptRef = useRef(kept)
  /** Traces starts from its state, so another one is another Traces. */
  const [round, setRound] = useState(0)

  const put = useCallback(
    (next: Kept, startAgain = false) => {
      keptRef.current = next
      setKept(next)
      const { own, agent } = next
      writePanelState(PAGE, chatId, { ...own, ...(agent && { agent }) })
      if (startAgain) setRound((count) => count + 1)
    },
    [chatId],
  )

  /** Also for a browser that keeps nothing. */
  const refusedRef = useRef(false)
  const askFirst = useCallback(() => {
    refusedRef.current = true
    if (chatId !== null) writePanelState(ASK_FIRST, chatId, true)
  }, [chatId])
  const forget = useCallback(
    (id: string) => chatId !== null && drop(chatId, id),
    [chatId, drop],
  )

  const onStateChange = useCallback(
    (state: TracesViewState) => {
      const { own, agent } = keptRef.current
      if (!agent?.on) return put({ own: state, agent })
      const { on, ...rest } = agent
      const filter = whatIsLeft(on.filter, state)
      const byHand = changedByHand(on.state, state)
      const takenOff = isOff(filter) && !isOff(on.filter)
      if (byHand || (takenOff && state.trace === null)) askFirst()
      // Unless a newer one is offered: that has no answer yet.
      if (takenOff && !agent.offered) forget(agent.seen)
      // Taken off letter by letter is still taken off. Anything else after
      // that, and the person goes on from here.
      const deletes = on.state.search.startsWith(state.search)
      const goesOn =
        isOff(filter) &&
        (on.listIsOwn ||
          (!takenOff &&
            changedByHand(
              deletes ? { ...on.state, search: state.search } : on.state,
              state,
            )))
      put(
        goesOn
          ? { own: state, agent: rest }
          : { own, agent: { ...rest, on: { ...on, filter, state } } },
      )
    },
    [askFirst, forget, put],
  )

  const show = useCallback(() => {
    if (!ask) return
    const { own } = keptRef.current
    const { id: seen, filter } = ask
    // On top of the person's own, never of an earlier one of the agent's: the
    // line only speaks of this one.
    const state = tracesStateFor(filter, own)
    const listIsOwn = opensOnly(filter) ? { listIsOwn: true as const } : {}
    put({ own, agent: { seen, on: { filter, state, ...listIsOwn } } }, true)
  }, [ask, put])

  const goBack = useCallback(() => {
    const { own, agent } = keptRef.current
    if (!agent) return
    const seen = ask?.id ?? agent.seen
    askFirst()
    put({ own, agent: { seen } }, true)
    forget(seen)
  }, [ask, askFirst, forget, put])

  /** No to an offer: everything on screen stays. */
  const decline = useCallback(() => {
    const { own, agent } = keptRef.current
    if (!agent) return
    askFirst()
    put({ own, agent: { ...agent, offered: undefined } })
    forget(agent.seen)
  }, [askFirst, forget, put])

  // Shown in every chat from now on: those Traces are the person's.
  useEffect(() => {
    const { own, agent } = keptRef.current
    if (chatId === null && agent) put({ own }, agent.on !== undefined)
  }, [chatId, put])

  /** What had the focus last in the panel, or in a menu it opened. */
  const usedRef = useRef<Element | null>(null)
  const onFocus = useCallback((event: { target: Element }) => {
    usedRef.current = event.target
  }, [])
  const touchedAtRef = useRef(Number.NEGATIVE_INFINITY)
  const onTouched = useCallback(() => {
    touchedAtRef.current = performance.now()
  }, [])
  useEffect(() => {
    const { own, agent } = keptRef.current
    if (!ask || !visible || !windowShown || ask.id === agent?.seen) return
    const { trace } = agent?.on?.state ?? own ?? {}
    const readsTrace = !!trace && trace !== agent?.on?.filter.trace_id
    const inUse =
      readsTrace ||
      performance.now() - touchedAtRef.current < STILL_USED_MS ||
      (usedRef.current !== null &&
        usedRef.current === document.activeElement) ||
      root.current?.matches(':hover')
    const refused = refusedRef.current || (chatId !== null && asksFirst(chatId))
    if (!refused && !inUse) show()
    else put({ own, agent: { ...agent, seen: ask.id, offered: true } })
  }, [ask, chatId, visible, windowShown, root, show, put])

  const { own, agent } = kept
  return {
    initialState: agent?.on?.state ?? own,
    round,
    onStateChange,
    onFocus,
    onTouched,
    /** What is on of the agent's filter; nothing once it was taken off and
     *  there is a way back. */
    on: agent?.on?.filter,
    offer: agent?.offered && ask?.id === agent.seen ? ask.filter : undefined,
    show,
    goBack,
    decline,
  }
}
