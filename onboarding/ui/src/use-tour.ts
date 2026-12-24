import type { Host } from '@iii-dev/console-ui'
import { sendInChat } from '@iii-dev/console-ui/chat'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { bindCondition, type Condition, type Fired, reconcileCondition } from './conditions'

/** The state scope the tour's agent steps report into; its chat is kept there too. */
const STATE_SCOPE = 'learn-iii'
const CHAT_SESSION_KEY = 'chat_session'
const TURN_COMPLETED = 'harness::on-turn-completed'

/**
 * Everything the tour knows and does, shared by its two faces: the floating
 * card (the overlay slot) and the page an older console opens in a pane.
 * The engine owns progress; this keeps the step being read, the conditions
 * bound, and which console screens the open step is waiting on.
 */

export interface Step {
  id: string
  title: string
  body: string
  anchors?: string[]
  condition?: Condition
  /**
   * A prompt the step sends: into a new chat under `agent` (a profile id),
   * the way a setup example prompt starts one, or into the tour's chat.
   */
  ask?: { text: string; label: string; agent?: string }
  /** A screen the step suggests closing, with what to show once it is gone. */
  /** A console screen the tour closes for the operator as the step opens. */
  to_close?: { screen: string }
  /** A screen the step opens (`label` is its button), with where it opens by hand. */
  to_open?: { screen: string; label: string; body: string; anchors: string[]; elsewhere?: string }
}

export interface Tour {
  id: string
  title: string
  description: string
  steps: Step[]
}

export interface StepRecord {
  status: 'complete'
  at: number
  fired?: { function_id: string | null; payload: unknown; at: number } | null
}

export type StepRecords = Record<string, StepRecord | undefined>

interface ProgressResponse {
  tours: Record<string, { steps?: StepRecords } | undefined>
  next_tour_id: string | null
  /** When the operator signed up for product updates; never the address. */
  subscribed_at?: number | null
}

export type StepState = 'complete' | 'active' | 'pending'

export interface TourController {
  tour: Tour | null
  records: StepRecords
  error: string | null
  /** Signed up for product updates, now or on an earlier visit. */
  subscribed: boolean
  markSubscribed: () => void
  /** The step being read; the front unless the operator stepped back. */
  open: string | null
  setOpen: (stepId: string | null) => void
  openStep: Step | null
  /** The first step still to do. */
  active: Step | undefined
  stateOf: (step: Step) => StepState
  complete: (stepId: string, fired?: Fired) => void
  ask: (step: Step) => void
  /** Why a step's prompt is not on its way. */
  notSent: { stepId: string; note: string } | null
  /** Open the step's `to_open` screen beside the chat. */
  openScreen: (step: Step) => void
  /** The open step's `to_open` screen is not open yet, here or anywhere. */
  awaitingScreen: boolean
  /** The open step's `to_open` screen is open, but in a tab not showing. */
  screenElsewhere: boolean
  /** What the spotlight frames for the open step. */
  framed: readonly string[] | null
  /** Read progress again — the card coming up after a step closed elsewhere. */
  refresh: () => void
}

/** Whether the chat is still there and not archived; yes when nobody can tell. */
async function canOpen(host: Host, sessionId: string): Promise<boolean> {
  try {
    const found = await host.iii.call<{ meta?: { metadata?: { archived_at?: unknown } } } | null>('session::get', {
      session_id: sessionId,
    })
    return Boolean(found) && !found?.meta?.metadata?.archived_at
  } catch {
    return true
  }
}

export function useTour(host: Host): TourController {
  const [tour, setTour] = useState<Tour | null>(null)
  const [records, setRecords] = useState<StepRecords>({})
  const [open, setOpen] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [subscribed, setSubscribed] = useState(false)
  // The records as last written, for the callbacks: two completions landing
  // together each see the other, and a step closes once.
  const recordsRef = useRef(records)
  recordsRef.current = records
  const completing = useRef(new Set<string>())

  useEffect(() => {
    let live = true
    void (async () => {
      try {
        const [list, progress] = await Promise.all([
          host.iii.call<{ tours: { id: string }[] }>('learn-iii::tours::list'),
          host.iii.call<ProgressResponse>('learn-iii::progress::get', {}),
        ])
        const id = progress.next_tour_id ?? list.tours[0]?.id
        if (!id) {
          if (live) setError('This engine has no tours registered.')
          return
        }
        const { tour: loaded } = await host.iii.call<{ tour: Tour }>('learn-iii::tours::get', { id })
        if (!live) return
        const stored = progress.tours[id]?.steps ?? {}
        setTour(loaded)
        setRecords(stored)
        setSubscribed(Boolean(progress.subscribed_at))
        setOpen(firstIncomplete(loaded, stored)?.id ?? loaded.steps[0]?.id ?? null)
      } catch (cause) {
        if (live) setError(errorMessage(cause))
      }
    })()
    return () => {
      live = false
    }
  }, [host])

  /**
   * Take in records that just closed steps, and move the reader on only from
   * the step that closed under them: someone reading an earlier step keeps
   * reading it, and finds the closed one done when they come back to it.
   */
  const settle = useCallback(
    (next: StepRecords, closed: readonly string[]) => {
      if (!tour) return
      recordsRef.current = next
      setRecords(next)
      setOpen((reading) =>
        reading !== null && closed.includes(reading) ? (firstIncomplete(tour, next)?.id ?? null) : reading,
      )
    },
    [tour],
  )

  const complete = useCallback(
    (stepId: string, fired?: Fired) => {
      if (!tour) return
      // The same step can be reported twice — its observer and a reconcile
      // read, a delivery the engine retries — and closes once.
      if (recordsRef.current[stepId]?.status === 'complete' || completing.current.has(stepId)) return
      completing.current.add(stepId)
      // The engine owns progress, so the tour moves only once the write
      // lands. A rejected write leaves the step where it was, instead of
      // showing complete until the next reload disagrees.
      void host.iii
        .call<{ step?: StepRecord }>('learn-iii::steps::complete', {
          tour_id: tour.id,
          step_id: stepId,
          ...(fired ? { fired: { function_id: fired.function_id, payload: fired.payload } } : {}),
        })
        .then((result) => {
          const current = recordsRef.current
          if (current[stepId]?.status === 'complete') return
          // The worker's own record, not a second copy of it: its payload is
          // capped and its timestamps are the ones a reload will show.
          settle({ ...current, [stepId]: result.step ?? { status: 'complete' as const, at: Date.now() } }, [stepId])
        })
        .catch((cause: unknown) => setError(errorMessage(cause)))
        .finally(() => completing.current.delete(stepId))
    },
    [host, tour, settle],
  )

  const refresh = useCallback(() => {
    if (!tour) return
    void host.iii
      .call<ProgressResponse>('learn-iii::progress::get', {})
      .then((progress) => {
        const stored = progress.tours[tour.id]?.steps ?? {}
        const current = recordsRef.current
        const closed = tour.steps
          .filter((step) => stored[step.id]?.status === 'complete' && current[step.id]?.status !== 'complete')
          .map((step) => step.id)
        if (closed.length > 0) settle({ ...current, ...stored }, closed)
      })
      // A failed read leaves the tour as it was; the next show reads again.
      .catch(() => {})
  }, [host, tour, settle])

  /**
   * Send the step's prompt. With an `agent` the console starts a new chat
   * under that profile and sends it there, the way the setup wizard's
   * example prompts start one (`host.chat.startChat`); without one the
   * prompt goes to that chat, or starts one when there is none any more. The
   * console does the sending either way, so the message is a normal turn —
   * the same one the step's condition is waiting for.
   *
   * A step with a condition closes when its observer fires; one without closes
   * here, because sending WAS the step.
   */
  // The chat the tour started last, kept in the engine's state so a later
  // step (or a reload) sends to that chat: shown again when the operator
  // closed its pane, selected again when they moved to another one.
  const chatSession = useRef<string | null>(null)
  /** The step whose prompt is being sent: a click meanwhile does nothing. */
  const asking = useRef<string | null>(null)
  /** Why a step's prompt is not on its way, shown under its button. */
  const [notSent, setNotSent] = useState<{ stepId: string; note: string } | null>(null)
  /** The stored tour chat, read now: a reset (which forgets it) must not
   * leave a cached id that an old chat's turn could complete a fresh step with. */
  const readTourChat = useCallback(async (): Promise<string | null> => {
    try {
      const stored = await host.iii.call<unknown>('state::get', { scope: STATE_SCOPE, key: CHAT_SESSION_KEY })
      chatSession.current = typeof stored === 'string' && stored ? stored : null
    } catch {
      chatSession.current = null
    }
    return chatSession.current
  }, [host])
  const tourChat = useCallback(
    async (): Promise<string | null> => chatSession.current ?? readTourChat(),
    [readTourChat],
  )

  const ask = useCallback(
    (step: Step) => {
      if (!step.ask || asking.current === step.id) return
      const { chat } = host
      const startChat = chat?.startChat
      if (!startChat) {
        setError('This console is too old to send a prompt for you. Type it in the chat instead.')
        return
      }
      const { text, agent } = step.ask
      const start = async () => {
        const id = await startChat({
          text,
          agent: agent ?? tour?.steps.find((other) => other.ask?.agent)?.ask?.agent,
        })
        chatSession.current = id
        // The pane in front follows the active chat on its own; a pane
        // that was not leading (the operator last touched another one)
        // is brought to the new chat here, so the message is seen going.
        chat.selectConversation?.(id)
        if (!step.condition) complete(step.id)
        await host.iii.call('state::set', { scope: STATE_SCOPE, key: CHAT_SESSION_KEY, value: id })
      }
      const send = async () => {
        const sessionId = agent ? null : await tourChat()
        if (!sessionId) return start()
        // A chat that is open takes it, also one that is not stored yet.
        if (chat.compose?.({ sessionId, text, submit: true }) === 'composed') {
          chat.selectConversation?.(sessionId)
        } else if (!(await canOpen(host, sessionId))) {
          // Asked before the chat is shown: its pane would stay empty.
          return start()
        } else if (!(await sendInChat(chat, { sessionId, text }))) {
          setNotSent({ stepId: step.id, note: 'The tour chat did not open, so nothing was sent. Try again.' })
          return
        }
        if (!step.condition) complete(step.id)
      }
      setNotSent(null)
      asking.current = step.id
      void send()
        .catch((cause: unknown) => setError(errorMessage(cause)))
        .finally(() => {
          asking.current = null
        })
    },
    [complete, host, tour, tourChat],
  )

  /**
   * Open the step's screen beside the chat, in the tab showing. The layout
   * change calls `ade::workspace::on-changed`, which `useScreenPresent`
   * follows, so the step moves on by itself.
   */
  const openScreen = useCallback(
    (step: Step) => {
      if (!step.to_open) return
      void host.iii
        .call('ade::workspace::open', { screen: step.to_open.screen, relative_to: 'chat' })
        .catch((cause: unknown) => setError(errorMessage(cause)))
    },
    [host],
  )

  // Every step that is still open for business gets its condition bound, so a
  // step can be satisfied before the operator reads down to it — and whether
  // the card is up, folded or closed, since the hook outlives the card. Keyed
  // on WHICH steps are open, not on the records object, so one step closing
  // does not unbind and rebind every other.
  const waiting = tour
    ? tour.steps
        .filter((step) => step.condition && records[step.id]?.status !== 'complete')
        .map((step) => step.id)
        .join(',')
    : ''
  useEffect(() => {
    if (!tour || !waiting) return
    const steps = tour.steps.filter((step) => waiting.split(',').includes(step.id))
    const unbinds = steps.map((step) =>
      bindCondition(host, `${tour.id}::${step.id}`, step.condition as Condition, (fired) => {
        if (step.condition?.function_id !== TURN_COMPLETED) return complete(step.id, fired)
        // A turn counts only in the tour's own chat: an example built from
        // setup, or any other chat, finishing a turn says nothing about it.
        const session = (fired.payload as { session_id?: unknown } | null)?.session_id
        void readTourChat().then((id) => {
          if (id && session === id) complete(step.id, fired)
        })
      }),
    )
    // Bind first, then read what each condition waits on: a write that
    // landed while nothing was listening (a reload, a restart, a console
    // without the tour loaded) still closes its step.
    let live = true
    for (const step of steps) {
      void reconcileCondition(host, step.condition as Condition).then((fired) => {
        if (live && fired) complete(step.id, fired)
      })
    }
    return () => {
      live = false
      for (const unbind of unbinds) unbind()
    }
  }, [host, tour, waiting, complete, readTourChat])

  const openStep = useMemo(() => tour?.steps.find((step) => step.id === open) ?? null, [tour, open])
  const active = tour ? firstIncomplete(tour, records) : undefined
  const stateOf = useCallback(
    (step: Step): StepState =>
      records[step.id]?.status === 'complete' ? 'complete' : step.id === active?.id ? 'active' : 'pending',
    [records, active],
  )

  const watching = openStep?.to_open?.screen ?? null
  const presence = useScreenPresent(host, watching)
  const awaitingScreen = Boolean(openStep?.to_open) && presence?.present === false
  // Open, but only in tabs that are not the one showing: the step's anchor
  // has nothing on screen to land on, so the step points at the tab instead.
  const screenElsewhere = Boolean(openStep?.to_open) && presence?.present === true && !presence.inActiveTab
  const elsewhereTab = screenElsewhere ? presence?.tabIds[0] : undefined
  const elsewhereAnchors = useMemo(
    () => (elsewhereTab ? [`[role="tab"][data-tab-id="${elsewhereTab}"]`] : null),
    [elsewhereTab],
  )

  /**
   * A `to_open` step points at where its screen opens for as long as it is
   * not open: that IS the step, so the box stays until the operator acts.
   */
  const framed = awaitingScreen
    ? (openStep?.to_open?.anchors ?? null)
    : screenElsewhere
      ? elsewhereAnchors
      : (openStep?.anchors ?? null)

  // A `to_close` step still to do closes its screen as it opens, to make
  // room. Once, per open: a step read again later leaves the layout alone.
  const closing = openStep?.to_close && records[openStep.id]?.status !== 'complete' ? openStep.to_close.screen : null
  useEffect(() => {
    if (!closing) return
    void host.iii.call('ade::workspace::close', { screen: closing }).catch(() => undefined)
  }, [host, closing])

  const markSubscribed = useCallback(() => setSubscribed(true), [])

  return {
    tour,
    records,
    error,
    subscribed,
    markSubscribed,
    open,
    setOpen,
    openStep,
    active,
    stateOf,
    complete,
    ask,
    notSent,
    openScreen,
    awaitingScreen,
    screenElsewhere,
    framed,
    refresh,
  }
}

interface ScreenPresence {
  /** In any workspace tab. */
  present: boolean
  /** In the tab that is showing. */
  inActiveTab: boolean
  /** The tabs holding it that are not showing. */
  tabIds: string[]
}

/**
 * Whether `screen` is in any workspace tab: `null` while unknown — not
 * watching, not read yet, or a console too old to say.
 *
 * The ADE worker calls `ade::workspace::on-changed` after every layout
 * write, opening or closing a pane or a tab included. That makes this
 * reactive rather than polled: one read of the layout per layout change, and
 * none while nothing moves. A console without that function leaves the
 * observer pending, and only the first read runs.
 *
 * Read once when the step opens too: the operator may have opened or closed
 * the screen before reading this far.
 */
function useScreenPresent(host: Host, screen: string | null): ScreenPresence | null {
  const [seen, setSeen] = useState<({ screen: string } & ScreenPresence) | null>(null)
  useEffect(() => {
    if (!screen) return
    let live = true
    const check = () =>
      void host.iii
        .call<{ tabs: { id: string; screens: string[]; active?: boolean }[] }>('ade::workspace::list')
        .then((ws) => {
          if (!live) return
          const holding = ws.tabs.filter((tab) => tab.screens.includes(screen))
          // A console that does not mark the showing tab is taken to be
          // showing it: the step then frames its own anchor, as it used to.
          const inActiveTab = holding.some((tab) => tab.active !== false)
          setSeen({
            screen,
            present: holding.length > 0,
            inActiveTab,
            tabIds: holding.filter((tab) => !tab.active).map((tab) => tab.id),
          })
        })
        // A console too old for `workspace::list` just never answers; the
        // step treats unknown as "on screen", so it is never a dead end.
        .catch(() => {})
    const localId = `learn-iii::layout::${screen}`
    let offHandler: () => void = () => {}
    let offObserver: () => void = () => {}
    try {
      offHandler = host.iii.on(localId, check)
      offObserver = host.iii.observe('ade::workspace::on-changed', `${localId}::${host.iii.browserId}`)
    } catch {
      // Same rule as `bindCondition`: no handler without its observer. The
      // read below still runs once.
      offHandler()
      offHandler = () => {}
    }
    // Observe first, then read: a change that landed before the observer still counts.
    check()
    return () => {
      live = false
      offObserver()
      offHandler()
    }
  }, [host, screen])
  return screen && seen?.screen === screen ? seen : null
}

export function firstIncomplete(tour: Tour, records: StepRecords): Step | undefined {
  return tour.steps.find((step) => records[step.id]?.status !== 'complete')
}
