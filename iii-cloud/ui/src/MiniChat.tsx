// The mini chat, once for the whole page: one small window over every project place (the Check, the Overview, a
// deployment, Logs, Settings...), always there. With no agent it is the pill "Ask your agent…" and a composer that
// starts it; while the agent works it shows its steps, the last lines of its chat and the composer; when it asks, its
// question with the choices as buttons; when it is done, what it made and the next action. What it says of the agent
// comes from agentView (the same words as the bars); the lines and the questions come from `iii-cloud::agent::feed`.
import type { Host } from '@iii-dev/console-ui'
import { Button, Checkbox, Eyebrow, IconButton, Markdown, ShadcnTextarea } from '@iii-dev/console-ui'
import { usePaneState } from '@iii-dev/console-ui/hooks'
import {
  ArrowUp,
  Bot,
  ExternalLink,
  FileText,
  GitPullRequest,
  Maximize2,
  Minus,
  Rocket,
  Sparkles,
  X,
} from '@iii-workers/icons'
import {
  type ReactNode,
  type RefObject,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { AgentControls } from './AgentRow'
import { agentNudge, agentSteps, checkBar, failureBar, isFloating, ofFailure } from './agentView'
import { FOLDER_NOTE, useChatBeside, useFolderNote, useLaunch } from './asked'
import { ChatPick, chatScope, scopeWords, usePickState } from './chatContext'
import { StatePill } from './cloud'
import { findings, location, needsYou } from './findings'
import { fixName, namedFix, turnWord, useFixLine } from './fixLine'
import { useFixWaits } from './fixWaits'
import { askAgent, canOpenChat, chatOf, openChatFor } from './handoff'
import { useActions, useChecking } from './hub'
import { canOpenIde, inWorkspace, openInIde } from './ide'
import { MarkIcon } from './marks'
import { MiniState, type Next, NextButton } from './miniState'
import {
  agentAsks,
  agentOn,
  agentScope,
  agoWords,
  deployWord,
  handoffDeploy,
  handoffPr,
  hasAgentContext,
  heldCall,
  isFailedDeploy,
  minutesLabel,
  plainMessage,
  servingDeploy,
  wantsTo,
  when,
  workingOnIds,
} from './model'
import { StepList, useNow } from './parts'
import type { Route } from './route'
import { SendsView } from './SendsView'
import type {
  AgentFeed,
  AgentRun,
  AgentSent,
  AskAnswer,
  ChatContext,
  Deploy,
  FeedAsk,
  FeedLine,
  HeldCall,
  Intent,
  Status,
} from './types'

/** The status word of a phase the window shows while the agent is not asking or done. */
const PHASE_WORD: Record<string, string> = {
  working: 'Working',
  starting: 'Starting',
  stalled: 'Stalled',
  waiting: 'Waiting',
}

/** What the person reads when another answer came first, by the decision the gate says stands. */
const DECIDED_BEFORE: Record<string, string> = {
  approved: 'It was already approved.',
  ran: 'It was already approved, and it ran.',
  denied: 'It was already denied.',
}

/** How often the feed is read while the agent works or asks, with the window open and with only the pill: a fallback,
    since every change the worker publishes of the agent (`iii-cloud::on-change`) reads it at once. */
const POLL_OPEN = 8000
const POLL_PILL = 20_000
/** What the window shows: the agent's last lines. */
const LINES = 4

type Shared = {
  host: Host
  status: Status
  go: (r: Route) => void
  open: boolean
  setOpen: (open: boolean) => void
  /** Where the focus goes when the window or the pill mounts next: the composer after the pill opened, the pill after Minimize. */
  want: RefObject<'composer' | 'pill' | null>
  /** Counts the presses of a page button that asks for the mini chat: the composer takes the focus. */
  focus: number
  /** A phone: opening the window never focuses the composer (the keyboard would scroll the header away). */
  narrow: boolean
  /** The full chat was opened beside the page: the mini chat hides until the person is back on the page. */
  onAway: () => void
  /** The agent is done and its work is still open (not merged, not closed): the window shows it. */
  done: boolean
  /** The person closes a done window. */
  close: () => void
  /** The action the finished work leaves, which the page's buttons also say. */
  next: Next
  /** Where the person is: sent with what they ask, and shown. */
  scope: ChatContext
  /** Beside the Check on a desktop: the window is a column of the page, resizable; Minimize makes it the pill. */
  dock: boolean
}

/** The page's children, and the mini chat over them. Never keyed by the hand-off: the page under it keeps its state. */
export function WithMiniChat({
  host,
  status,
  go,
  route,
  narrow = false,
  children,
}: {
  host: Host
  status: Status
  go: (r: Route) => void
  /** Where the person is: what "this" is when they ask. */
  route?: Route | null
  /** A phone: the window starts as the pill, so it never covers the page's main action. */
  narrow?: boolean
  children: ReactNode
}) {
  const [pick, setPick] = usePickState()
  const scope = chatScope(route, status, pick)
  const available = hasAgentContext(status, route && 'env' in route ? route.env : undefined)
  const a = status.agent
  // Open or minimized is the person's, kept per hand-off in one map (no remount: the page under the window keeps its
  // state when a hand-off starts); missing: not decided yet (a new hand-off).
  // ponytail: one entry per hand-off ever seen, a few bytes each; prune if it ever matters.
  const id = a?.handoff_id ?? ''
  const [opens, setOpens] = usePaneState<Record<string, boolean>>('iii-cloud:mini:open', {})
  const setOpen = useCallback((v: boolean) => setOpens((m) => ({ ...m, [id]: v })), [id, setOpens])
  const slot = useRef<HTMLDivElement>(null)
  const maxDock = useFit(slot, available)
  const dock = !narrow && route?.at === 'deploy' && !route.deploy && maxDock >= DOCK.min
  // By itself it opens only where it is a column of its own (the Check, on a wide pane): over the page it would cover
  // what the person is using, so there it is the pill, which says the same, until they press it.
  const open = opens[id] ?? (dock && agentOn(status))
  const want = useRef<'composer' | 'pill' | null>(null)
  const [focus, setFocus] = useState(0)
  // The window the person wrote in stays when what they asked becomes a hand-off, except on a phone, where it covers
  // the page.
  const last = useRef({ id, open })
  useEffect(() => {
    const was = last.current
    last.current = { id, open }
    if (id && was.id !== id && was.open && !narrow && opens[id] === undefined) setOpen(true)
  }, [id, open, narrow, opens, setOpen])
  const show = useCallback(() => {
    setOpen(true)
    setFocus((n) => n + 1)
  }, [setOpen])
  const asks = agentAsks(status)
  // Done stays until what this hand-off made is live, or the person closes it.
  const [closeds, setCloseds] = usePaneState<Record<string, boolean>>('iii-cloud:mini:closed', {})
  const closed = a?.went_up || (closeds[id] ?? false)
  const setClosed = (v: boolean) => setCloseds((m) => ({ ...m, [id]: v }))
  const pr = handoffPr(status)
  const done = available && a?.state === 'done' && !closed && pr?.state !== 'MERGED'
  const envId = status.check?.environment_id ?? status.project?.environment?.id ?? ''
  // What waits in Needs you comes with its own button, the same one here.
  const shownEnv = route && 'env' in route && route.env ? route.env : envId
  const waits = useFixWaits(host, status, shownEnv)
  const line = useFixLine(host, status, shownEnv, waits?.commit)
  const fix = useMemo(() => namedFix(waits, line), [waits, line])
  const next = useMemo<Next>(
    () =>
      fix?.next ?? {
        label: pr?.state === 'OPEN' ? 'Merge and deploy on the Check' : 'Open the check',
        run: () => go({ at: 'deploy', env: envId }),
      },
    [fix, pr?.state, go, envId],
  )
  const value = useMemo(
    () => ({ open, asks, next: fix?.next ?? (done ? next : null), fix, line, show, go }),
    [open, asks, done, next, fix, line, show, go],
  )
  return (
    <MiniState.Provider value={value}>
      <ChatPick.Provider value={available ? setPick : null}>{children}</ChatPick.Provider>
      {available ? (
        <MiniChat
          host={host}
          status={status}
          go={go}
          open={open}
          setOpen={setOpen}
          want={want}
          focus={focus}
          narrow={narrow}
          done={done}
          close={() => setClosed(true)}
          next={next}
          scope={scope}
          dock={dock}
          slot={slot}
          maxDock={maxDock}
        />
      ) : null}
    </MiniState.Provider>
  )
}

/**
 * The console has no signal that a screen it placed is still open, so the mini chat hides when "Open full chat"
 * opens that chat beside the page, and comes back at the person's next press or focus on the page.
 */
function MiniChat({
  slot,
  maxDock,
  ...p
}: Omit<Shared, 'onAway'> & { slot: RefObject<HTMLDivElement | null>; maxDock: number }) {
  const [away, setAway] = useState(false)
  // A hand-off that places its chat beside the page hides the window the same way.
  const beside = useChatBeside()
  const seen = useRef(beside)
  useEffect(() => {
    if (beside === seen.current) return
    seen.current = beside
    setAway(true)
  }, [beside])
  useEffect(() => {
    if (!away) return
    const page: EventTarget = slot.current?.closest('.iii-cloud-shell') ?? document
    const back = () => setAway(false)
    page.addEventListener('pointerdown', back)
    page.addEventListener('focusin', back)
    return () => {
      page.removeEventListener('pointerdown', back)
      page.removeEventListener('focusin', back)
    }
  }, [away])
  const a = p.status.agent
  const shared = { ...p, onAway: () => setAway(true) }
  // Docked, the page gives the window a column of the person's width (`--iii-cloud-dock`).
  const [preferred, setWidth] = usePaneState<number>('iii-cloud:mini:dock', DOCK.start)
  const width = Math.min(preferred, maxDock)
  const docked = p.dock && p.open && !away
  useLayoutEffect(() => {
    const shell = slot.current?.closest<HTMLElement>('.iii-cloud-shell')
    if (!shell || !docked) return
    shell.dataset.dock = ''
    shell.style.setProperty('--iii-cloud-dock', `${width}px`)
    return () => {
      delete shell.dataset.dock
      shell.style.removeProperty('--iii-cloud-dock')
    }
  }, [docked, width])
  return (
    <div className="iii-cloud-mini-slot" ref={slot}>
      {docked ? <DockEdge width={width} max={maxDock} onWidth={setWidth} /> : null}
      {away ? null : !a || a.state === 'stopped' ? <Idle {...shared} /> : <Active {...shared} agent={a} />}
    </div>
  )
}

/** The docked window's width: where it starts, and the least and most a drag or the arrow keys give it. */
const DOCK = { start: 380, min: 320, max: 640, step: 24 }

/** The docked window's left edge: drag it, or focus it and use the arrow keys, to change its width. */
function DockEdge({ width, max, onWidth }: { width: number; max: number; onWidth: (w: number) => void }) {
  const clamp = (w: number) => Math.round(Math.min(max, Math.max(DOCK.min, w)))
  return (
    // biome-ignore lint/a11y/useSemanticElements: a focusable window splitter (WAI-ARIA), not a thematic break
    <div
      className="iii-cloud-mini-edge"
      role="separator"
      aria-orientation="vertical"
      aria-label="Resize your agent's chat"
      aria-valuemin={DOCK.min}
      aria-valuemax={max}
      aria-valuenow={width}
      tabIndex={0}
      onKeyDown={(e) => {
        const by = e.key === 'ArrowLeft' ? DOCK.step : e.key === 'ArrowRight' ? -DOCK.step : 0
        if (!by) return
        e.preventDefault()
        onWidth(clamp(width + by))
      }}
      onPointerDown={(e) => {
        const from = e.clientX
        const edge = e.currentTarget
        edge.setPointerCapture(e.pointerId)
        const move = (m: PointerEvent) => onWidth(clamp(width + from - m.clientX))
        const end = () => {
          edge.removeEventListener('pointermove', move)
          edge.removeEventListener('lostpointercapture', end)
        }
        edge.addEventListener('pointermove', move)
        edge.addEventListener('lostpointercapture', end)
      }}
    />
  )
}

/**
 * What the window must clear, measured: the page's own bottom bar (the pill sits above it) and the on-screen keyboard
 * (the sheet shrinks to what is left above it). Both are written as CSS variables on the slot; the sheet and the
 * pill read them on a phone. Answers the widest column the pane can give the window (`on`: there is a window).
 */
function useFit(slot: RefObject<HTMLDivElement | null>, on: boolean) {
  const [maxDock, setMaxDock] = useState(DOCK.max)
  useLayoutEffect(() => {
    const el = slot.current
    const shell = el?.closest<HTMLElement>('.iii-cloud-shell')
    if (!el || !shell) return
    const vv = window.visualViewport
    const fit = () => {
      const bar = shell.querySelector('.iii-cloud-cs-bar, .iii-cloud-recbar, .iii-cloud-logs-bar')
      // Use the whole pane. Its content width shrinks when the dock opens and would toggle narrow mode in a loop.
      const { bottom: foot, width } = shell.getBoundingClientRect()
      if (width) setMaxDock(Math.min(DOCK.max, Math.floor(width) - 720))
      const lift = bar ? Math.max(0, foot - bar.getBoundingClientRect().top) : 0
      el.style.setProperty('--iii-cloud-mini-lift', `${Math.round(lift)}px`)
      // The keyboard covers the pane's foot; the visual viewport is what stays above it.
      const kb = vv ? Math.max(0, foot - vv.height - vv.offsetTop) : 0
      el.style.setProperty('--iii-cloud-mini-kb', `${Math.round(kb)}px`)
      el.style.setProperty('--iii-cloud-mini-vh', vv ? `${Math.round(vv.height)}px` : '100dvh')
    }
    fit()
    const seen = new MutationObserver(fit)
    seen.observe(shell, { childList: true, subtree: true })
    const size = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(fit)
    size?.observe(shell)
    shell.addEventListener('scroll', fit, { capture: true, passive: true })
    vv?.addEventListener('resize', fit)
    vv?.addEventListener('scroll', fit)
    return () => {
      seen.disconnect()
      size?.disconnect()
      shell.removeEventListener('scroll', fit, { capture: true })
      vv?.removeEventListener('resize', fit)
      vv?.removeEventListener('scroll', fit)
    }
  }, [slot, on])
  return maxDock
}

/** The status dot of the window: solid (the shared one pulses a halo while live), as the boards draw it. */
const MiniDot = ({ mark }: { mark: 'live' | 'ok' | 'warn' }) => (
  <span className="iii-cloud-mini-dot" data-mark={mark} aria-hidden />
)

const PillIcon = ({ children }: { children: ReactNode }) => <span className="iii-cloud-mini-bot">{children}</span>

/** The small form: a pill with its words, and a dot when the agent said something new. */
function Pill({
  words,
  lead,
  unread,
  want,
  onOpen,
}: {
  words: string
  lead: ReactNode
  unread?: boolean
  want: RefObject<'composer' | 'pill' | null>
  onOpen: () => void
}) {
  const me = useRef<HTMLButtonElement>(null)
  // Minimize hands the focus back to the pill.
  useEffect(() => {
    if (want.current !== 'pill') return
    want.current = null
    me.current?.focus()
  }, [want])
  return (
    <button
      ref={me}
      type="button"
      className="iii-cloud-mini-pill"
      aria-label={`Show your agent: ${words}`}
      onClick={() => {
        want.current = 'composer'
        onOpen()
      }}
    >
      {lead}
      <span>{words}</span>
      {unread ? <span className="iii-cloud-mini-unread" role="status" aria-label="New message" /> : null}
    </button>
  )
}

const scopeOf = (s: Status) =>
  [s.project?.cloud_project?.name, s.project?.environment?.name].filter(Boolean).join(' · ')

/** The window's frame: the head (the bot, the title, the status word and what it adds, the buttons) and the body. */
function Frame({
  label,
  mark,
  scope,
  about,
  word,
  since,
  onMin,
  onFull,
  onClose,
  children,
}: {
  label: string
  mark: 'live' | 'ok' | 'warn' | null
  /** `project · environment`, in mono beside the title. */
  scope?: string
  /** What the person talks about now ("Check · No healthcheck"): what "this" is in what they ask. */
  about?: string
  word?: string
  since?: string
  onMin: () => void
  /** The head's way into the full chat (canvas: ↗ beside minimise). */
  onFull?: () => void
  onClose?: () => void
  children: ReactNode
}) {
  return (
    <section
      className="iii-cloud-mini"
      aria-label={label}
      tabIndex={-1}
      onKeyDown={(e) => {
        if (e.key === 'Escape' && !e.defaultPrevented) {
          e.stopPropagation()
          onMin()
        }
      }}
    >
      <header className="iii-cloud-mini-head">
        <Bot aria-hidden />
        <b>Your agent</b>
        {scope ? (
          <span className="iii-cloud-mini-scope" title={scope}>
            {scope}
          </span>
        ) : null}
        {word && mark ? (
          <span className="iii-cloud-mini-word">
            <StatePill tone={mark === 'ok' ? 'ok' : mark === 'warn' ? 'warn' : 'info'}>{word}</StatePill>
          </span>
        ) : (
          <>
            {mark ? <MiniDot mark={mark} /> : null}
            {word ? <span className="iii-cloud-mini-word">{word}</span> : null}
          </>
        )}
        {since ? (
          <span className="iii-cloud-mini-since" title={since}>
            {since}
          </span>
        ) : (
          <span className="iii-cloud-grow" />
        )}
        {onClose ? (
          <IconButton label="Close" variant="ghost" onClick={onClose}>
            <X />
          </IconButton>
        ) : null}
        <IconButton label="Minimize" variant="ghost" onClick={onMin}>
          <Minus />
        </IconButton>
        {onFull ? (
          <IconButton label="Open the chat in full" variant="ghost" onClick={onFull}>
            <ExternalLink />
          </IconButton>
        ) : null}
      </header>
      {about ? (
        <p className="iii-cloud-mini-about">
          <span>About</span> {about}
        </p>
      ) : null}
      {children}
    </section>
  )
}

/** The composer: Enter sends, Shift+Enter breaks the line; off while it sends; the worker's refusal under it. */
function Composer({
  value,
  onChange,
  onSend,
  placeholder,
  busy,
  disabled,
  error,
  area,
  start,
  stop,
}: {
  value: string
  onChange: (v: string) => void
  onSend: () => void
  placeholder: string
  busy: boolean
  disabled?: boolean
  error?: string | null
  area: RefObject<HTMLTextAreaElement | null>
  /** The idle form: a taller field and "Start the agent" instead of the arrow. */
  start?: boolean
  /** Stop, in the field beside the arrow (canvas b09). */
  stop?: ReactNode
}) {
  const off = busy || disabled
  const empty = !value.trim()
  return (
    <form
      className="iii-cloud-mini-composer"
      data-start={start ? '' : undefined}
      onSubmit={(e) => {
        e.preventDefault()
        if (!off && !empty) onSend()
      }}
    >
      <div className="iii-cloud-mini-field">
        <ShadcnTextarea
          ref={area}
          aria-label={placeholder}
          placeholder={placeholder}
          rows={start ? 3 : 1}
          value={value}
          disabled={off}
          onChange={(e) => onChange(e.target.value)}
          onKeyDown={(e) => {
            if (e.key !== 'Enter' || e.shiftKey || e.nativeEvent.isComposing) return
            e.preventDefault()
            if (!off && !empty) onSend()
          }}
        />
        {start ? null : stop}
        {start ? null : (
          <IconButton label="Send" variant="ghost" type="submit" disabled={off || empty}>
            <ArrowUp />
          </IconButton>
        )}
      </div>
      {start ? (
        <Button type="submit" variant="primary" disabled={off || empty}>
          Start the agent
        </Button>
      ) : null}
      {error ? (
        <p className="iii-cloud-mini-error" role="alert">
          {error}
        </p>
      ) : null}
    </form>
  )
}

/** Where the agent starts, said once: the project, the environment and the folder it works in. */
const startsOn = (s: Status) => {
  const where = s.project?.workspace?.mode === 'checkout' ? 'in your folder' : 'in a separate copy'
  const names = [s.project?.cloud_project?.name, s.project?.environment?.name].filter(Boolean).join(' · ')
  return `It starts on ${names || 'this project'}, ${where}.${where === 'in your folder' ? '' : ' Nothing changes in your folder.'}`
}

/**
 * Starters: drafts the person edits and sends; none is sent by itself. A question is answered and changes nothing; the
 * words that say "fix" let the agent fix, of what the person is on (a starter may name its own scope).
 */
function starters(s: Status, scope: ChatContext): { label: string; text: string; context?: ChatContext }[] {
  // Only the deployment the person is on: never the environment's last failed one by itself.
  const failed = scope.deployment_id
    ? s.deploys.find((d) => d.id === scope.deployment_id && isFailedDeploy(d))
    : undefined
  return [
    ...(failed
      ? [
          { label: `Why did #${failed.number} fail?`, text: `Why did deployment #${failed.number} fail?` },
          {
            label: `Fix deployment #${failed.number}`,
            text: `Fix deployment #${failed.number} and tell me what you changed`,
          },
        ]
      : []),
    ...(scope.problem_id
      ? [{ label: 'Explain this', text: 'What does this mean for my deploy, and what would fix it?' }]
      : []),
    ...(scope.place === 'logs'
      ? [{ label: 'Explain these lines', text: 'What do these lines say is happening?' }]
      : []),
    ...(s.check?.problems.length
      ? [
          {
            label: 'Fix what the check found',
            text: 'Fix what the check found and tell me what you changed',
            context: { place: 'check' as const, check_id: s.check.id },
          },
        ]
      : []),
    {
      label: 'What blocks this deploy?',
      text: 'What blocks this environment from deploying, and what should I do first?',
    },
  ]
}

/** No agent: the pill, and the window with a composer that starts one. */
function Idle({ host, status: s, open, setOpen, want, focus, narrow, scope }: Shared) {
  const launch = useLaunch()
  const launching = launch?.kind === 'launching'
  const [text, setText] = useState('')
  // A starter's own scope, until the person sends it or edits the text away.
  const [using, setUsing] = useState<{ text: string; context: ChatContext } | null>(null)
  const [busy, setBusy] = useState(false)
  const area = useRef<HTMLTextAreaElement>(null)
  useEffect(() => {
    if (!open) return
    if (!narrow && (focus || want.current === 'composer')) area.current?.focus()
    // A phone: the window itself, so Esc reaches it without the keyboard opening or the page scrolling.
    else if (narrow && focus) area.current?.closest<HTMLElement>('section')?.focus({ preventScroll: true })
    if (want.current === 'composer') want.current = null
  }, [focus, open, want, narrow])
  if (!open) {
    return (
      <Pill
        want={want}
        words="Ask your agent…"
        lead={
          <PillIcon>
            <Sparkles aria-hidden />
          </PillIcon>
        }
        onOpen={() => setOpen(true)}
      />
    )
  }
  // The worker reads the words: a question is answered read-only, "fix" words start a fix of what the person is on.
  const start = async () => {
    setBusy(true)
    try {
      const t = text.trim()
      if (await askAgent(host, s, t, undefined, using?.text === text ? using.context : scope)) {
        setText('')
        setUsing(null)
      }
    } finally {
      setBusy(false)
    }
  }
  return (
    <Frame
      label="Your agent"
      scope={scopeOf(s)}
      about={scopeWords(scope, s)}
      mark={null}
      since="· nothing running"
      onMin={() => {
        want.current = 'pill'
        setOpen(false)
      }}
    >
      <div className="iii-cloud-mini-body">
        <p className="iii-cloud-mini-note">{startsOn(s)}</p>
        <div className="iii-cloud-mini-chips">
          {starters(s, scope).map((c) => (
            <Button
              key={c.label}
              variant="secondary"
              size="sm"
              onClick={() => {
                setText(c.text)
                setUsing(c.context ? { text: c.text, context: c.context } : null)
                area.current?.focus()
              }}
            >
              {c.label}
            </Button>
          ))}
        </div>
      </div>
      <Composer
        start
        area={area}
        value={text}
        onChange={setText}
        onSend={() => void start()}
        placeholder="Ask, or say what your agent should do"
        busy={busy || launching}
        disabled={!host.chat?.compose}
        error={
          launch?.kind === 'refused'
            ? plainMessage(launch.error)
            : launch?.kind === 'model'
              ? 'Not sent: set up a model in the Harness, then send this again. Check and deploy stay available.'
              : launch?.kind === 'asks' && !launch.after
                ? 'Not sent: your agent has a question open. Answer it in its chat first.'
                : null
        }
      />
    </Frame>
  )
}

/** The newest lines of the agent's chat, read while it works or asks (and once when it is done). */
function useFeed(host: Host, session: string | null, live: boolean, fast: boolean, handoff: string, pulse: string) {
  const [feed, setFeed] = useState<AgentFeed | null>(null)
  const [tick, setTick] = useState(0)
  const [fails, setFails] = useState(0)
  useEffect(() => {
    void tick
    void pulse
    if (!session) {
      setFeed(null)
      return
    }
    let stop = false
    let timer: ReturnType<typeof setTimeout> | undefined
    const load = async () => {
      try {
        const f = await host.iii.call<AgentFeed>('iii-cloud::agent::feed', { handoff_id: handoff })
        if (!stop) {
          setFeed({ session_id: f?.session_id ?? null, lines: f?.lines ?? [], asks: f?.asks ?? [] })
          setFails(0)
        }
      } catch {
        // The next read tries again; the window keeps what it had, and says so after a few misses.
        if (!stop) setFails((n) => n + 1)
      }
      if (!stop && live) timer = setTimeout(load, fast ? POLL_OPEN : POLL_PILL)
    }
    void load()
    return () => {
      stop = true
      clearTimeout(timer)
    }
  }, [host, session, live, fast, tick, handoff, pulse])
  return { feed, failed: fails >= FEED_FAILS, reload: useCallback(() => setTick((n) => n + 1), []) }
}

/** Reads of the feed that fail in a row before the window says it can't read the chat. */
const FEED_FAILS = 3

/** What the agent's work deployed: the deployment and where it stands, one row like the pull request's. */
function DeployCard({ d, serving }: { d: Deploy; serving: string | null }) {
  return (
    <a className="iii-cloud-mini-card" href={d.console_url} target="_blank" rel="noreferrer">
      <Rocket aria-hidden />
      <span>
        <b>Deployment #{d.number}</b>
        <span className="iii-cloud-mono">
          {d.commit.sha.slice(0, 7)} · {deployWord(d, serving)}
        </span>
      </span>
      <ExternalLink aria-hidden />
      <span className="iii-cloud-sr"> (opens in a new tab)</span>
    </a>
  )
}

/** `onFile`: a function call line (wire role `tool`) that names a file opens it (in the IDE); absent, it stays text. */
function Lines({ lines, onFile }: { lines: FeedLine[]; onFile?: (path: string) => void }) {
  if (!lines.length) return null
  return (
    <div className="iii-cloud-mini-lines" role="log" aria-label="Its chat">
      {lines.slice(-LINES).map((l) =>
        l.role === 'tool' ? (
          <div key={l.id} className="iii-cloud-mini-function">
            <FileText aria-hidden />
            {l.path && onFile ? (
              <button
                type="button"
                className="iii-cloud-mono iii-cloud-mini-file"
                aria-label={`${l.text}: open ${l.path} in the IDE`}
                onClick={() => onFile(l.path as string)}
              >
                {l.text}
              </button>
            ) : (
              <span className="iii-cloud-mono">{l.text}</span>
            )}
          </div>
        ) : (
          <div key={l.id} className="iii-cloud-mini-say" data-from={l.role}>
            {/* The agent writes markdown (**#76**, `test`): the console's renderer, as in its chat. */}
            {l.role === 'agent' ? <Markdown>{l.text}</Markdown> : l.text}
          </div>
        ),
      )}
    </div>
  )
}

/** A question, cut to a few lines with "Show all" when it is long. */
function Question({ text }: { text: string }) {
  const [all, setAll] = useState(false)
  const [cut, setCut] = useState(false)
  const me = useRef<HTMLParagraphElement>(null)
  // "Show all" only when the text really is cut: the page measures it, at this width.
  useLayoutEffect(() => {
    const el = me.current
    if (!el || all) return
    const measure = () => setCut(el.scrollHeight > el.clientHeight + 1)
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const size = new ResizeObserver(measure)
    size.observe(el)
    return () => size.disconnect()
  }, [text, all])
  return (
    <>
      <p ref={me} data-clamped={all ? undefined : ''}>
        {text}
      </p>
      {cut || all ? (
        <Button className="iii-cloud-mini-more" variant="ghost" size="sm" onClick={() => setAll(!all)}>
          {all ? 'Show less' : 'Show all'}
        </Button>
      ) : null}
    </>
  )
}

/**
 * The agent's open questions, answered here. One question with one pick: its choices as buttons, a tap sends it. Several
 * questions, or several picks: each question's choices to pick, then "Send answers" (a question left without a pick
 * is skipped). The agent's preferred choice says so. Once sent, "Answer sent".
 */
function AskCard({
  ask,
  question,
  position,
  answered,
  busy,
  onPick,
  onAnswers,
  onChat,
}: {
  ask?: FeedAsk
  question: string
  /** "1 of 2" when the agent has more than one question open. */
  position?: string
  answered: boolean
  busy: boolean
  onPick: (label: string) => void
  onAnswers: (answers: AskAnswer[]) => void
  onChat?: () => void
}) {
  const qs = ask ? [ask, ...(ask.more ?? [])] : []
  const one = qs.length === 1 && !qs[0].multi_select
  // The tapped choice says it is on its way; the picks of a grouped ask, per question.
  const [picked, setPicked] = useState<string | null>(null)
  const [picks, setPicks] = useState<string[][]>([])
  const toggle = (i: number, label: string, many: boolean) =>
    setPicks((all) => {
      const next = [...all]
      const now = next[i] ?? []
      next[i] = many ? (now.includes(label) ? now.filter((x) => x !== label) : [...now, label]) : [label]
      return next
    })
  const choiceText = (c: FeedAsk['choices'][number]) => (
    <>
      <span>{c.label}</span>
      {c.description ? <small>{c.description}</small> : null}
      {c.recommended ? <small className="iii-cloud-mini-rec">Recommended</small> : null}
    </>
  )
  return (
    <div className="iii-cloud-mini-ask" role="status">
      <span className="iii-cloud-mini-asklead">
        <Eyebrow>{`Your agent asks${position ? ` · ${position}` : ''}`}</Eyebrow>
      </span>
      {one || !ask ? <Question text={ask?.question ?? question} /> : null}
      {answered ? <p className="iii-cloud-mini-note">Answer sent. Your agent picks it up from here.</p> : null}
      {ask && !answered && one
        ? ask.choices.map((c) => (
            <Button
              key={c.label}
              className="iii-cloud-mini-choice"
              variant="secondary"
              disabled={busy}
              onClick={() => {
                setPicked(c.label)
                onPick(c.label)
              }}
            >
              {busy && picked === c.label ? <span>Sending…</span> : choiceText(c)}
            </Button>
          ))
        : null}
      {ask && !answered && !one ? (
        <>
          {qs.map((q, i) => (
            <fieldset key={`${q.header ?? ''}:${q.question}`} className="iii-cloud-mini-q">
              <legend>
                <Question text={q.question} />
                {q.multi_select ? <small className="iii-cloud-mini-note">Pick any</small> : null}
              </legend>
              {q.choices.map((c) => (
                <Button
                  key={c.label}
                  className="iii-cloud-mini-choice"
                  variant="secondary"
                  aria-pressed={(picks[i] ?? []).includes(c.label)}
                  disabled={busy}
                  onClick={() => toggle(i, c.label, !!q.multi_select)}
                >
                  {choiceText(c)}
                </Button>
              ))}
            </fieldset>
          ))}
          <Button
            variant="primary"
            disabled={busy || !picks.some((p) => p?.length)}
            onClick={() =>
              onAnswers(
                qs.map((q, i) => {
                  const p = picks[i] ?? []
                  const header = q.header ?? ''
                  return !p.length
                    ? { header, skipped: true }
                    : q.multi_select
                      ? { header, choices: p }
                      : { header, choice: p[0] }
                }),
              )
            }
          >
            {busy ? 'Sending…' : 'Send answers'}
          </Button>
        </>
      ) : null}
      {!ask && !answered ? (
        onChat ? (
          <Button variant="primary" onClick={onChat}>
            Answer in the full chat
          </Button>
        ) : (
          <p className="iii-cloud-mini-note">Answer in your agent's chat.</p>
        )
      ) : null}
    </div>
  )
}

/**
 * A call the machine holds for the person's OK: what it would do, and the two answers. When the words don't say all of
 * it the chat does, beside Approve; when there are no words at all, a name is not enough to say yes to, so the chat
 * takes Approve's place.
 */
function OkCard({
  held,
  decided,
  busy,
  onAnswer,
  onChat,
}: {
  held: HeldCall
  decided: boolean | null
  busy: boolean
  onAnswer: (allow: boolean) => void
  onChat?: () => void
}) {
  const chat = (label: string, variant: 'primary' | 'ghost') =>
    onChat ? (
      <Button variant={variant} onClick={onChat}>
        {label}
      </Button>
    ) : null
  return (
    <div className="iii-cloud-mini-body">
      <div className="iii-cloud-mini-ask" role="status">
        <Eyebrow>Waits for your OK</Eyebrow>
        <p>{`Your agent ${wantsTo(held)}.`}</p>
        {held.sends ? <SendsView sends={held.sends} /> : null}
        {decided !== null ? (
          <p className="iii-cloud-mini-note">
            {decided ? 'Approved. Your agent goes on.' : "Denied. Your agent is told, and doesn't do it."}
          </p>
        ) : held.words === undefined ? (
          <p className="iii-cloud-mini-note">Reading what it would do…</p>
        ) : (
          <>
            {held.words ? (
              <Button variant="primary" disabled={busy} onClick={() => onAnswer(true)}>
                Approve
              </Button>
            ) : (
              chat('Open chat', 'primary')
            )}
            {held.words && held.words_cut && !held.sends ? chat('See all of it', 'ghost') : null}
            <Button variant="secondary" disabled={busy} onClick={() => onAnswer(false)}>
              Deny
            </Button>
          </>
        )}
      </div>
    </div>
  )
}

/** The one button that brings the agent's chat forward; the window hides only if a chat really opened beside it. */
function OpenChat({ host, session, onAway }: { host: Host; session: string; onAway: () => void }) {
  return (
    <Button
      variant="secondary"
      onClick={() => {
        if (openChatFor(host, session)) onAway()
      }}
    >
      Open full chat
    </Button>
  )
}

/** An agent: working, asking or done. */
function Active({
  host,
  status: s,
  go,
  open,
  setOpen,
  want,
  focus,
  narrow,
  onAway,
  done: shown,
  close,
  next,
  scope,
  agent: a,
}: Shared & { agent: AgentRun }) {
  const now = useNow(1000)
  // On a phone the console may place the chat out of sight: the sheet stays, so the person is never left with nothing.
  const away = () => {
    if (!narrow) onAway()
  }
  const c = s.check
  const envId = c?.environment_id ?? s.project?.environment?.id ?? ''
  const running = useChecking(host, envId) || c?.run?.status === 'running'
  const folder = useFolderNote(c?.id) ? FOLDER_NOTE : undefined
  const kind = a.kind ?? s.handoff_brief?.kind
  // What the person asks for in this chat about another deployment is a fix of its own, which waits for this one.
  const { fix, line } = useContext(MiniState)
  const { waiting, read: readLine } = line
  // A question, or a fix the person paused to ask one: the agent reads and changes nothing, so no fix steps show.
  const asking = kind === 'ask' || (!!a.intent && a.intent !== 'fix' && !a.studying)
  const held = heldCall(a)
  const f = findings(s)
  const left = f.agent.filter((i) => !i.fixed && i.severity === 'block')
  const scoped = agentScope(s) ?? []
  const current = workingOnIds(s)
  const leader = a.state === 'working' ? (left.find((i) => i.problem && current.has(i.problem.id)) ?? left[0]) : null
  const missing = needsYou(s).values.length
  const bar = asking
    ? null
    : ofFailure(kind)
      ? failureBar(host, s, now)
      : checkBar({
          host,
          status: s,
          now,
          replaced: !!c && !!s.check_stale && !running,
          engaged: true,
          asks: agentAsks(s),
          ready: !!c?.ready && !running,
          running,
          problems: left.length,
          locks: 0,
          left: 0,
          others: [],
          byYou: false,
          folder,
          nudge: agentNudge(host, s, {
            lines: left.length,
            failedRun: c?.run?.status === 'failed',
            agentRun: false,
            running,
            missing,
          }),
          canAsk: false,
          ask: () => undefined,
          float: true,
        })
  const pr = handoffPr(s)
  const made = handoffDeploy(s)
  const done = a.state === 'done'
  const mode = done
    ? shown
      ? 'done'
      : null
    : a.unreachable
      ? 'working'
      : held
        ? 'approval'
        : (asking ? agentAsks(s) : bar?.phase === 'asks')
          ? 'asks'
          : asking || (bar && isFloating(bar.phase))
            ? 'working'
            : null
  const session = chatOf(a)
  // The hold the person answered here: said until the agent goes on, or is held at another call.
  const [decided, setDecided] = useState<{ at: number; allow: boolean } | null>(null)
  const unsupported = !!a.chat_unsupported
  const { feed, failed, reload } = useFeed(
    host,
    mode && !unsupported ? (a.session_id ?? null) : null,
    mode === 'working' || mode === 'asks' || mode === 'approval',
    open,
    a.handoff_id,
    // Every change the worker publishes of the agent reads the chat again.
    `${a.state}:${a.steps}:${a.last_activity_at}`,
  )
  const actions = useActions(host)
  const [text, setText] = useState('')
  const area = useRef<HTMLTextAreaElement>(null)
  useEffect(() => {
    if (!open) return
    if (!narrow && (focus || want.current === 'composer')) {
      // The composer is off while the card asks for the full chat: its button takes the focus, so Esc still reaches the window.
      const frame = area.current?.closest('section')
      if (area.current && !area.current.disabled) area.current.focus()
      else (frame?.querySelector<HTMLElement>('.iii-cloud-mini-ask button:not(:disabled)') ?? frame)?.focus()
    }
    // A phone: the window itself, so Esc reaches it without the keyboard opening or the page scrolling.
    else if (narrow && focus) area.current?.closest<HTMLElement>('section')?.focus({ preventScroll: true })
    if (want.current === 'composer') want.current = null
  }, [focus, open, want, narrow])
  // The question the person answered here: "Answer sent" until the agent stops asking.
  const [answeredAsk, setAnsweredAsk] = useState<FeedAsk | null>(null)
  useEffect(() => {
    if (mode !== 'asks') setAnsweredAsk(null)
  }, [mode])
  // Unread: the newest line is not the one last seen (kept per session); the first read is the baseline.
  const lines = feed?.lines.length
    ? feed.lines
    : a.current
      ? [{ id: 'current', role: 'tool' as const, text: a.current }]
      : []
  const newest = feed?.lines.at(-1)?.id
  const [seen, setSeen] = usePaneState<string | null>(`iii-cloud:mini:seen:${a.session_id}`, null)
  useEffect(() => {
    if (newest && (open || seen === null)) setSeen(newest)
  }, [newest, open, seen, setSeen])
  // A done agent that was closed or whose pull request merged leaves the pill for the next one. One that only needs a
  // word (a message to send, a chat that is lost) has its bar on the page.
  if (!mode)
    return done ? (
      <Idle
        host={host}
        status={s}
        go={go}
        open={open}
        setOpen={setOpen}
        want={want}
        focus={focus}
        narrow={narrow}
        onAway={onAway}
        done={false}
        close={close}
        next={next}
        scope={scope}
        dock={false}
      />
    ) : null

  const doing = mode === 'working' && kind === 'auto'
  const since = minutesLabel(now - Date.parse(a.started_at))
  const steps = agentSteps({
    agent: a,
    found: c?.problems.length ?? 0,
    toFix: scoped.length || left.length,
    left: left.length,
    at: leader ? left.indexOf(leader) + 1 : 0,
    fixed: Math.max(0, (scoped.length || left.length) - left.length),
    where: leader ? location(leader.file, leader.line, leader.target) : null,
    valuesLeft: missing,
    checked: !!c?.ready && !running,
    env: s.project?.environment?.name ?? '',
    may: s.handoff_brief?.auto ?? null,
  })
  const at = steps.findIndex((x) => x.state === 'now')
  // The ask the page can take an answer for; and the one it shows (the answered one stays, so "Answer sent" has a card).
  const ask = mode === 'asks' ? feed?.asks[0] : undefined
  // "Answer sent" only while no open ask is another question than the one answered: a newer question shows.
  const answered =
    mode === 'asks' && !!answeredAsk && (ask ? ask.question_id === answeredAsk.question_id : !feed?.asks.length)
  const card = answered ? answeredAsk : (ask ?? feed?.asks[0])
  const index = feed?.asks.findIndex((x) => x.question_id === card?.question_id) ?? -1
  const position = feed && feed.asks.length > 1 && index >= 0 ? `${index + 1} of ${feed.asks.length}` : undefined
  // The feed's asks could not be read, or none can be answered here: the composer cannot answer, and says where to.
  const toChat = mode === 'asks' && !ask && !answered
  // The composer answers a one-question ask in the person's words; a grouped one is answered in its card.
  const words = ask && !ask.more?.length ? ask : undefined
  const grouped = !!ask && !words
  const stale = !!a.unreachable
  const heardAt = agoWords(a.last_activity_at ?? a.started_at) || when(a.last_activity_at ?? a.started_at)
  const word = stale
    ? "Can't reach it"
    : mode === 'approval'
      ? 'Waits for your OK'
      : mode === 'asks'
        ? 'Asks you'
        : mode === 'done'
          ? 'Done'
          : (PHASE_WORD[bar?.phase ?? 'working'] ?? 'Waiting')
  const waits = mode === 'asks' || mode === 'approval'
  const mark = stale || waits ? 'warn' : mode === 'done' ? 'ok' : 'live'
  const unread = !open && (waits || (!!newest && seen !== null && seen !== newest))
  const pillWords = stale
    ? "Can't reach your agent"
    : mode === 'working' && a.studying
      ? 'Reading the failure'
      : mode === 'working' && bar?.phase === 'working' && at >= 0
        ? `Working · step ${at + 1} of ${steps.length}`
        : mode === 'done'
          ? `Done${pr ? ` · PR #${pr.number}` : ''}`
          : word
  if (!open) {
    return (
      <Pill want={want} words={pillWords} unread={unread} lead={<MiniDot mark={mark} />} onOpen={() => setOpen(true)} />
    )
  }

  const sent = async (id: string, payload: Record<string, unknown>) => {
    const out = await actions.call<AgentSent>(id.split('::')[2], id, { handoff_id: a.handoff_id, ...payload })
    if (out) {
      reload()
      void readLine()
    }
    return out
  }
  // The chat's own way to answer a held call, for the hold that was read: the gate refuses it when that one is gone.
  const decide = async (h: HeldCall, allow: boolean) => {
    const out = await actions.call<{ resolved?: boolean; standing?: string }>(
      allow ? 'approve' : 'deny',
      'approval::resolve',
      {
        session_id: h.session_id,
        function_call_id: h.function_call_id,
        decision: allow ? 'allow' : 'deny',
        pending_at: h.pending_at,
        ...(h.namespace ? { namespace: h.namespace } : {}),
      },
    )
    if (!out) return
    if (out.resolved === false)
      actions.setError({
        code: 'NOT_DECIDED',
        message:
          DECIDED_BEFORE[out.standing ?? ''] ??
          'Nothing was decided: this was already answered, or changed since you read it.',
      })
    else setDecided({ at: h.pending_at, allow })
  }
  // The person's words: an answer to a one-question ask, else a turn the worker reads (`intent` from a button).
  const talk = async (t: string, intent?: Intent) => {
    const out = words
      ? await sent('iii-cloud::agent::answer', { question_id: words.question_id, text: t })
      : await sent('iii-cloud::agent::send', {
          text: t,
          // Resuming the existing fix never adds the row that happens to be selected now.
          ...(intent === 'fix' && kind !== 'ask' ? {} : { context: scope }),
          ...(intent ? { intent } : {}),
        })
    if (out && words) setAnsweredAsk(words)
    return out
  }
  const send = async () => {
    if (toChat || grouped) return
    if (await talk(text.trim())) setText('')
  }
  const fixable =
    !!scope.problem_id ||
    !!s.check?.problems.length ||
    s.deploys.some((d) => d.id === scope.deployment_id && isFailedDeploy(d))
  // What this turn may do, said where the person writes: nothing changes until they say to fix.
  const mood =
    !asking || waits ? null : (
      <div className="iii-cloud-mini-body iii-cloud-mini-mood">
        <p className="iii-cloud-mini-note" role="status">
          {kind === 'ask'
            ? a.intent === 'investigate'
              ? 'Investigating: your agent reads the code and the logs, and changes nothing.'
              : 'Questions only: your agent answers and changes nothing.'
            : 'Its fix waits while you ask: your agent answers and changes nothing.'}
        </p>
        {kind === 'ask' ? (
          fixable ? (
            <Button size="sm" variant="secondary" disabled={!!actions.busy} onClick={() => void talk('Fix it.', 'fix')}>
              Let it fix this
            </Button>
          ) : null
        ) : (
          <Button
            size="sm"
            variant="secondary"
            disabled={!!actions.busy}
            onClick={() => void talk('Continue the fix.', 'fix')}
          >
            Continue the fix
          </Button>
        )}
      </div>
    )
  // What only needs a word on the page (a message to send, a check going on) is the bar's: here the note of a
  // phase that says more than the status word (it waits for something, it stalled, it is starting).
  const note: ReactNode[] =
    mode === 'working' && bar && bar.phase !== 'working' ? [bar.title, bar.sub] : mode === 'done' ? [bar?.sub] : []
  const noted = note.filter(Boolean)
  const onChat = canOpenChat(host) && session
  const stepList = (
    <StepList
      label="Its steps"
      steps={steps.map((st) => ({
        key: st.key,
        lead: (
          <MarkIcon
            mark={st.state === 'done' ? 'ok' : st.state === 'now' ? (waits ? 'warn' : 'work') : 'wait'}
            size="sm"
            ring
            decorative
          />
        ),
        title: st.label,
        detail: st.detail,
        state: st.state,
      }))}
    />
  )
  return (
    <Frame
      label={doing ? 'Your agent, doing it for you' : 'Your agent'}
      scope={scopeOf(s)}
      about={scopeWords(scope, s)}
      mark={mark}
      word={word}
      since={stale ? `· last heard ${heardAt}` : waits ? '' : `· ${since}`}
      onMin={() => {
        want.current = 'pill'
        setOpen(false)
      }}
      onFull={
        onChat && !stale
          ? () => {
              if (openChatFor(host, session)) away()
            }
          : undefined
      }
      onClose={
        mode === 'done'
          ? () => {
              close()
              setOpen(false)
            }
          : undefined
      }
    >
      {stale ? (
        <div className="iii-cloud-mini-body">
          <p className="iii-cloud-mini-note" role="status">
            Can't reach your agent's chat · last heard {heardAt}. Open its chat to see if it still runs, or stop it.
          </p>
          {onChat ? <OpenChat host={host} session={session} onAway={away} /> : null}
        </div>
      ) : mode === 'working' ? (
        <div className="iii-cloud-mini-body">
          {noted.length ? (
            <p className="iii-cloud-mini-note">
              {noted.map((n, i) => (
                <span key={i}>{n}</span>
              ))}
            </p>
          ) : null}
          {a.studying ? (
            <p className="iii-cloud-mini-note" role="status">
              It reads the failure first and changes nothing. Then it fixes it, in its copy.
            </p>
          ) : asking ? null : (
            stepList
          )}
          {s.handoff_brief?.auto ? (
            <Checkbox
              className="iii-cloud-mini-askfirst"
              title="Chosen when you pressed Do it for me"
              label="Ask me before it deploys"
              checked={!s.handoff_brief.auto.may_deploy}
              disabled
              readOnly
            />
          ) : null}
        </div>
      ) : mode === 'asks' && !asking && !a.studying ? (
        <div className="iii-cloud-mini-body">{stepList}</div>
      ) : mode === 'done' && noted.length ? (
        <div className="iii-cloud-mini-body">
          <p className="iii-cloud-mini-note">{noted}</p>
        </div>
      ) : null}
      {waiting.length ? (
        <div className="iii-cloud-mini-body">
          <p className="iii-cloud-mini-note" role="status">
            {waiting.map((f) => `${fixName(f)}: ${turnWord(f.position).toLowerCase()}`).join(' · ')}
          </p>
        </div>
      ) : null}
      {unsupported ? (
        <div className="iii-cloud-mini-body">
          <p className="iii-cloud-mini-note" role="status">
            This machine's harness can't show your agent's chat here. Update the harness worker.
          </p>
        </div>
      ) : stale ? null : failed ? (
        <div className="iii-cloud-mini-body">
          <p className="iii-cloud-mini-note" role="status">
            Can't read your agent's chat right now.
          </p>
          {onChat ? <OpenChat host={host} session={session} onAway={away} /> : null}
        </div>
      ) : (
        <Lines
          lines={lines}
          onFile={canOpenIde(host) ? (p) => openInIde(host, { type: 'file', path: inWorkspace(s, p) }) : undefined}
        />
      )}
      {held && mode === 'approval' ? (
        <OkCard
          held={held}
          decided={decided?.at === held.pending_at ? decided.allow : null}
          busy={actions.busy === 'approve' || actions.busy === 'deny'}
          onAnswer={(allow) => void decide(held, allow)}
          onChat={
            canOpenChat(host)
              ? () => {
                  if (openChatFor(host, held.session_id)) away()
                }
              : undefined
          }
        />
      ) : null}
      {mode === 'asks' && !stale ? (
        <div className="iii-cloud-mini-body">
          <AskCard
            ask={card}
            question={a.question ?? 'Your agent has a question in its chat.'}
            position={position}
            answered={answered}
            busy={actions.busy === 'answer'}
            onPick={(label) =>
              void sent('iii-cloud::agent::answer', { question_id: ask?.question_id, choice: label }).then((out) => {
                if (out && ask) setAnsweredAsk(ask)
              })
            }
            onAnswers={(answers) =>
              void sent('iii-cloud::agent::answer', { question_id: ask?.question_id, answers }).then((out) => {
                if (out && ask) setAnsweredAsk(ask)
              })
            }
            onChat={
              onChat
                ? () => {
                    if (openChatFor(host, session)) away()
                  }
                : undefined
            }
          />
        </div>
      ) : null}
      {mood}
      {mode === 'done' && !asking ? (
        <div className="iii-cloud-mini-body">
          {pr ? (
            <a className="iii-cloud-mini-card" href={pr.url} target="_blank" rel="noreferrer">
              <GitPullRequest aria-hidden />
              <span>
                <b>Pull request #{pr.number}</b>
                <span className="iii-cloud-mono">{pr.head}</span>
              </span>
              <ExternalLink aria-hidden />
              <span className="iii-cloud-sr"> (opens in a new tab)</span>
            </a>
          ) : null}
          {made ? <DeployCard d={made} serving={servingDeploy(s)?.id ?? null} /> : null}
          <span className="iii-cloud-mini-next">
            {fix?.next
              ? fix.title
              : `Next: ${pr?.state === 'OPEN' ? 'merge it, then deploy' : made ? 'see how it went' : 'check it again'}`}
          </span>
          <NextButton next={next} />
        </div>
      ) : null}
      <Composer
        area={area}
        value={text}
        onChange={setText}
        onSend={() => void send()}
        placeholder={
          toChat
            ? 'Answer in the full chat'
            : grouped
              ? 'Answer the questions above'
              : words
                ? 'Answer in your words…'
                : mode === 'done'
                  ? 'Ask for more…'
                  : 'Tell your agent something…'
        }
        busy={actions.busy === 'send' || actions.busy === 'answer'}
        disabled={!a.session_id || toChat || grouped}
        error={actions.error ? plainMessage(actions.error) : null}
        stop={
          mode === 'done' ? null : (
            <AgentControls host={host} agent={a} chat={false} branch={s.project?.workspace?.branch} />
          )
        }
      />
      <footer className="iii-cloud-mini-foot">
        {onChat && !stale ? (
          <Button
            className="iii-cloud-mini-link"
            variant="ghost"
            onClick={() => {
              if (openChatFor(host, session)) away()
            }}
          >
            Open full chat
            <Maximize2 aria-hidden />
          </Button>
        ) : (
          <span />
        )}
        <span className="iii-cloud-mini-copy iii-cloud-mono">
          {s.project?.workspace?.mode === 'checkout' ? 'works in your folder' : 'works in a copy'}
        </span>
      </footer>
    </Frame>
  )
}
