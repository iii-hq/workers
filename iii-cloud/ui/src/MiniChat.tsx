// The mini chat, once for the whole page: one small window over every project place (the Check, the Overview, a
// deployment, Logs, Settings...), always there. With no agent it is the pill "Ask your agent…" and a composer that
// starts it; while the agent works it shows its steps, the last lines of its chat and the composer; when it asks, its
// question with the choices as buttons; when it is done, what it made and the next action. What it says of the agent
// comes from agentView (the same words as the bars); the lines and the questions come from `iii-cloud::agent::feed`.
import type { Host } from '@iii-dev/console-ui'
import { Button, Checkbox, IconButton, Markdown, ShadcnTextarea } from '@iii-dev/console-ui'
import { usePaneState } from '@iii-dev/console-ui/hooks'
import {
  ArrowUp,
  Bot,
  ChevronUp,
  ExternalLink,
  FileText,
  GitPullRequest,
  Maximize2,
  Minus,
  Rocket,
  Sparkles,
  X,
} from 'lucide-react'
import { type ReactNode, type RefObject, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { AgentControls } from './AgentRow'
import { withCheck } from './AutoButton'
import { agentNudge, agentSteps, checkBar, failureBar, isFloating } from './agentView'
import { FOLDER_NOTE, useChatBeside, useFolderNote, useLaunch } from './asked'
import { findings, location, needsYou } from './findings'
import { canOpenChat, chatOf, handOff, openChatFor } from './handoff'
import { useActions, useChecking } from './hub'
import { canOpenIde, inWorkspace, openInIde } from './ide'
import { MarkIcon } from './marks'
import { MiniState, type Next, NextButton } from './miniState'
import {
  agentAsks,
  agentOn,
  agentScope,
  deployWord,
  handoffDeploy,
  handoffPr,
  isFailedDeploy,
  minutesLabel,
  plainMessage,
  servingDeploy,
  workingOnIds,
} from './model'
import { StepList, useNow } from './parts'
import type { Route } from './route'
import type { AgentFeed, AgentRun, Deploy, FeedAsk, FeedLine, Status } from './types'

/** The status word of a phase the window shows while the agent is not asking or done. */
const PHASE_WORD: Record<string, string> = {
  working: 'Working',
  starting: 'Starting',
  stalled: 'Stalled',
  waiting: 'Waiting',
}

/** How often the feed is read while the agent works or asks: with the window open, and with only the pill. */
const POLL_OPEN = 3000
const POLL_PILL = 10_000
/** What the window shows: the agent's last lines. */
const LINES = 4

type Shared = {
  host: Host
  status: Status
  go: (r: Route) => void
  open: boolean
  setOpen: (open: boolean) => void
  /** Counts the presses of a page button that asks for the mini chat: the composer takes the focus. */
  focus: number
  /** The full chat was opened beside the page: the mini chat hides until the person is back on the page. */
  onAway: () => void
  /** The agent is done and its work is still open (not merged, not closed): the window shows it. */
  done: boolean
  /** The person closes a done window. */
  close: () => void
  /** The action the finished work leaves, which the page's buttons also say. */
  next: Next
}

/** The page's children, and the mini chat over them. */
export function WithMiniChat({
  host,
  status,
  go,
  children,
}: {
  host: Host
  status: Status
  go: (r: Route) => void
  children: ReactNode
}) {
  const [open, setOpen] = useState(false)
  const [focus, setFocus] = useState(0)
  // A new piece of work (a new hand-off, or the agent going back to work) opens the window.
  const a = status.agent
  const working = agentOn(status) && a?.state === 'working'
  useEffect(() => {
    if (agentOn(status)) setOpen(true)
  }, [a?.handoff_id, working])
  const show = useCallback(() => {
    setOpen(true)
    setFocus((n) => n + 1)
  }, [])
  const asks = agentAsks(status)
  // Done stays until the pull request this hand-off made merges or the person closes it.
  const [closed, setClosed] = usePaneState<boolean>(`iii-cloud:mini:closed:${a?.handoff_id}`, false)
  const pr = handoffPr(status)
  const done = a?.state === 'done' && !closed && pr?.state !== 'MERGED'
  const envId = status.check?.environment_id ?? status.project?.environment?.id ?? ''
  const next = useMemo<Next>(
    () => ({
      label: pr?.state === 'OPEN' ? 'Merge and deploy on the Check' : 'Open the Check',
      run: () => go({ at: 'deploy', env: envId }),
    }),
    [pr?.state, go, envId],
  )
  const value = useMemo(() => ({ open, asks, next: done ? next : null, show }), [open, asks, done, next, show])
  return (
    <MiniState.Provider value={value}>
      {children}
      <MiniChat
        host={host}
        status={status}
        go={go}
        open={open}
        setOpen={setOpen}
        focus={focus}
        done={done}
        close={() => setClosed(true)}
        next={next}
      />
    </MiniState.Provider>
  )
}

/**
 * The console has no signal that a screen it placed is still open, so the mini chat hides when "Open full chat"
 * opens that chat beside the page, and comes back at the person's next press or focus on the page.
 */
function MiniChat(p: Omit<Shared, 'onAway'>) {
  const [away, setAway] = useState(false)
  const slot = useRef<HTMLDivElement>(null)
  useFit(slot)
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
  return (
    <div className="iii-cloud-mini-slot" ref={slot}>
      {away ? null : !a || a.state === 'stopped' ? <Idle {...shared} /> : <Active {...shared} agent={a} />}
    </div>
  )
}

/**
 * What the window must clear, measured: the page's own bottom bar (the pill sits above it) and the on-screen keyboard
 * (the sheet shrinks to what is left above it). Both are written as CSS variables on the slot; the sheet and the
 * pill read them on a phone.
 */
function useFit(slot: RefObject<HTMLDivElement | null>) {
  useEffect(() => {
    const el = slot.current
    const shell = el?.closest<HTMLElement>('.iii-cloud-shell')
    if (!el || !shell) return
    const vv = window.visualViewport
    const fit = () => {
      const bar = shell.querySelector('.iii-cloud-cs-bar, .iii-cloud-recbar')
      const foot = shell.getBoundingClientRect().bottom
      const lift = bar ? Math.max(0, foot - bar.getBoundingClientRect().top) : 0
      el.style.setProperty('--iii-cloud-mini-lift', `${Math.round(lift)}px`)
      // The keyboard covers the layout viewport's foot; the visual viewport is what stays above it.
      const kb = vv ? Math.max(0, window.innerHeight - vv.height - vv.offsetTop) : 0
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
  }, [slot])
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
  onOpen,
}: {
  words: string
  lead: ReactNode
  unread?: boolean
  onOpen: () => void
}) {
  return (
    <button type="button" className="iii-cloud-mini-pill" aria-label={`Show your agent: ${words}`} onClick={onOpen}>
      {lead}
      <span>{words}</span>
      <ChevronUp aria-hidden className="iii-cloud-mini-chev" />
      {unread ? <span className="iii-cloud-mini-unread" role="status" aria-label="New message" /> : null}
    </button>
  )
}

/** The window's frame: the head (the bot, the title, the status word and what it adds, the buttons) and the body. */
function Frame({
  label,
  mark,
  word,
  since,
  onMin,
  onClose,
  children,
}: {
  label: string
  mark: 'live' | 'ok' | 'warn' | null
  word?: string
  since?: string
  onMin: () => void
  onClose?: () => void
  children: ReactNode
}) {
  return (
    <section className="iii-cloud-mini" aria-label={label}>
      <header className="iii-cloud-mini-head">
        <Bot aria-hidden />
        <b>Your agent</b>
        {mark ? <MiniDot mark={mark} /> : null}
        {word ? <span className="iii-cloud-mini-word">{word}</span> : null}
        <span className="iii-cloud-mini-since">{since}</span>
        {onClose ? (
          <IconButton label="Close" variant="ghost" onClick={onClose}>
            <X />
          </IconButton>
        ) : null}
        <IconButton label="Minimize" variant="ghost" onClick={onMin}>
          <Minus />
        </IconButton>
      </header>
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

/** Starters: drafts the person edits and sends; none is sent by itself. */
function starters(s: Status): { label: string; text: string }[] {
  const envId = s.project?.environment?.id
  const failed = s.deploys.find((d) => d.environment_id === envId && isFailedDeploy(d))
  return [
    ...(failed
      ? [
          {
            label: `Fix deployment #${failed.number}`,
            text: `Fix deployment #${failed.number} and tell me what you changed`,
          },
        ]
      : []),
    ...(s.check?.problems.length
      ? [{ label: 'Fix what the check found', text: 'Fix what the check found and tell me what you changed' }]
      : []),
    {
      label: 'What blocks this deploy?',
      text: 'Tell me what blocks this environment from deploying, and what to do first',
    },
  ]
}

/** No agent: the pill, and the window with a composer that starts one. */
function Idle({ host, status: s, open, setOpen, focus }: Shared) {
  const actions = useActions(host)
  const launching = useLaunch()?.kind === 'launching'
  const [text, setText] = useState('')
  const [busy, setBusy] = useState(false)
  const area = useRef<HTMLTextAreaElement>(null)
  useEffect(() => {
    if (focus && open) area.current?.focus()
  }, [focus, open])
  if (!open) {
    return (
      <Pill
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
  const start = async () => {
    setBusy(true)
    try {
      // The person's words are the message: for the failed deployment when there is one, else for the check.
      const envId = s.project?.environment?.id
      const deploy = s.deploys.find((d) => d.environment_id === envId && isFailedDeploy(d))
      const from = deploy ? s : await withCheck(host, s, actions)
      if (
        from &&
        (await handOff(host, from, deploy ? 'deploy_fix' : 'ready', deploy, undefined, text.trim(), {
          auto: true,
          own: true,
        }))
      )
        setText('')
    } finally {
      setBusy(false)
    }
  }
  return (
    <Frame label="Your agent" mark={null} since="· nothing running" onMin={() => setOpen(false)}>
      <div className="iii-cloud-mini-body">
        <p className="iii-cloud-mini-note">{startsOn(s)}</p>
        <div className="iii-cloud-mini-chips">
          {starters(s).map((c) => (
            <Button
              key={c.label}
              variant="secondary"
              size="sm"
              onClick={() => {
                setText(c.text)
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
        placeholder="What should your agent do?"
        busy={busy || launching}
        disabled={!host.chat?.compose}
      />
    </Frame>
  )
}

/** The newest lines of the agent's chat, read while it works or asks (and once when it is done). */
function useFeed(host: Host, session: string | null, live: boolean, fast: boolean) {
  const [feed, setFeed] = useState<AgentFeed | null>(null)
  const [tick, setTick] = useState(0)
  useEffect(() => {
    void tick
    if (!session) {
      setFeed(null)
      return
    }
    let stop = false
    let timer: ReturnType<typeof setTimeout> | undefined
    const load = async () => {
      try {
        const f = await host.iii.call<AgentFeed>('iii-cloud::agent::feed', {})
        if (!stop) setFeed({ session_id: f?.session_id ?? null, lines: f?.lines ?? [], asks: f?.asks ?? [] })
      } catch {
        // The next read tries again; the window keeps what it had.
      }
      if (!stop && live) timer = setTimeout(load, fast ? POLL_OPEN : POLL_PILL)
    }
    void load()
    return () => {
      stop = true
      clearTimeout(timer)
    }
  }, [host, session, live, fast, tick])
  return { feed, reload: useCallback(() => setTick((n) => n + 1), []) }
}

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

/** `onFile`: a tool line that names a file opens it (in the IDE); absent, it stays text. */
function Lines({ lines, onFile }: { lines: FeedLine[]; onFile?: (path: string) => void }) {
  if (!lines.length) return null
  return (
    <div className="iii-cloud-mini-lines" role="log" aria-label="Its chat">
      {lines.slice(-LINES).map((l) =>
        l.role === 'tool' ? (
          <div key={l.id} className="iii-cloud-mini-tool">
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

/** The agent's question: its choices as buttons, the one it recommends the ink primary; else all secondary. */
function AskCard({
  ask,
  question,
  busy,
  onPick,
}: {
  ask?: FeedAsk
  question: string
  busy: boolean
  onPick: (label: string) => void
}) {
  return (
    <div className="iii-cloud-mini-ask">
      <span className="iii-cloud-mini-asklead">
        <MarkIcon mark="warn" size="sm" decorative />
        Your agent asks
      </span>
      <p>{ask?.question ?? question}</p>
      {ask?.answerable
        ? ask.choices.map((c) => (
            <Button
              key={c.label}
              variant={c.recommended ? 'primary' : 'secondary'}
              disabled={busy}
              title={c.description}
              onClick={() => onPick(c.label)}
            >
              {c.label}
            </Button>
          ))
        : null}
    </div>
  )
}

/** An agent: working, asking or done. */
function Active({
  host,
  status: s,
  go,
  open,
  setOpen,
  focus,
  onAway,
  done: shown,
  close,
  next,
  agent: a,
}: Shared & { agent: AgentRun }) {
  const now = useNow(1000)
  const c = s.check
  const envId = c?.environment_id ?? s.project?.environment?.id ?? ''
  const running = useChecking(host, envId) || c?.run?.status === 'running'
  const folder = useFolderNote(c?.id) ? FOLDER_NOTE : undefined
  const kind = a.kind ?? s.handoff_brief?.kind
  const f = findings(s)
  const left = f.agent.filter((i) => !i.fixed && i.severity === 'block')
  const scoped = agentScope(s) ?? []
  const current = workingOnIds(s)
  const leader = a.state === 'working' ? (left.find((i) => i.problem && current.has(i.problem.id)) ?? left[0]) : null
  const missing = needsYou(s).values.length
  const bar =
    kind === 'deploy_fix'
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
    : bar?.phase === 'asks'
      ? 'asks'
      : bar && isFloating(bar.phase)
        ? 'working'
        : null
  const session = chatOf(a)
  const { feed, reload } = useFeed(
    host,
    mode ? (a.session_id ?? null) : null,
    mode === 'working' || mode === 'asks',
    open,
  )
  const actions = useActions(host)
  const [text, setText] = useState('')
  const area = useRef<HTMLTextAreaElement>(null)
  useEffect(() => {
    if (focus && open) area.current?.focus()
  }, [focus, open])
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
        focus={focus}
        onAway={onAway}
        done={false}
        close={close}
        next={next}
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
  const ask = mode === 'asks' ? feed?.asks.find((x) => x.answerable) : undefined
  const word =
    mode === 'asks' ? 'Asks you' : mode === 'done' ? 'Done' : (PHASE_WORD[bar?.phase ?? 'working'] ?? 'Waiting')
  const mark = mode === 'asks' ? 'warn' : mode === 'done' ? 'ok' : 'live'
  const unread = !open && !!newest && seen !== null && seen !== newest
  const pillWords =
    mode === 'working' && bar?.phase === 'working' && at >= 0
      ? `Working · step ${at + 1} of ${steps.length}`
      : mode === 'done'
        ? `Done${pr ? ` · PR #${pr.number}` : ''}`
        : word
  if (!open) {
    return <Pill words={pillWords} unread={unread} lead={<MiniDot mark={mark} />} onOpen={() => setOpen(true)} />
  }

  const sent = async (id: string, payload: Record<string, unknown>) => {
    const out = await actions.call(id.split('::')[2], id, payload)
    if (out) reload()
    return out
  }
  const send = async () => {
    const t = text.trim()
    const out = ask
      ? await sent('iii-cloud::agent::answer', { question_id: ask.question_id, text: t })
      : await sent('iii-cloud::agent::send', { text: t })
    if (out) setText('')
  }
  // What only needs a word on the page (a message to send, a check going on) is the bar's: here the note of a
  // phase that says more than the status word (it waits for something, it stalled, it is starting).
  const note: ReactNode[] =
    mode === 'working' && bar && bar.phase !== 'working' ? [bar.title, bar.sub] : mode === 'done' ? [bar?.sub] : []
  const noted = note.filter(Boolean)
  const onChat = canOpenChat(host) && session
  return (
    <Frame
      label={doing ? 'Your agent, doing it for you' : 'Your agent'}
      mark={mark}
      word={word}
      since={mode === 'asks' && at >= 0 ? `· step ${at + 1} of ${steps.length}` : `· ${since}`}
      onMin={() => setOpen(false)}
      onClose={
        mode === 'done'
          ? () => {
              close()
              setOpen(false)
            }
          : undefined
      }
    >
      {mode === 'working' ? (
        <div className="iii-cloud-mini-body">
          {noted.length ? (
            <p className="iii-cloud-mini-note">
              {noted.map((n, i) => (
                <span key={i}>{n}</span>
              ))}
            </p>
          ) : null}
          <StepList
            label="Its steps"
            steps={steps.map((st) => ({
              key: st.key,
              lead: (
                <MarkIcon
                  mark={st.state === 'done' ? 'ok' : st.state === 'now' ? 'work' : 'wait'}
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
      ) : mode === 'asks' ? (
        <div className="iii-cloud-mini-body">
          <div
            className="iii-cloud-mini-prog"
            role="img"
            aria-label={at >= 0 ? `Step ${at + 1} of ${steps.length}` : 'Its steps'}
          >
            {steps.map((st) => (
              <span key={st.key} data-state={st.state} />
            ))}
          </div>
          {at >= 0 ? (
            <p className="iii-cloud-mini-note">
              Paused at step {at + 1} of {steps.length}: {steps[at].label}
              {steps[at].detail ? ` · ${steps[at].detail}` : ''}
            </p>
          ) : null}
        </div>
      ) : mode === 'done' && noted.length ? (
        <div className="iii-cloud-mini-body">
          <p className="iii-cloud-mini-note">{noted}</p>
        </div>
      ) : null}
      <Lines
        lines={lines}
        onFile={canOpenIde(host) ? (p) => openInIde(host, { type: 'file', path: inWorkspace(s, p) }) : undefined}
      />
      {mode === 'asks' ? (
        <div className="iii-cloud-mini-body">
          <AskCard
            ask={ask}
            question={a.question ?? 'Your agent has a question in its chat.'}
            busy={actions.busy === 'answer'}
            onPick={(label) => void sent('iii-cloud::agent::answer', { question_id: ask?.question_id, choice: label })}
          />
        </div>
      ) : null}
      {mode === 'done' ? (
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
            Next: {pr?.state === 'OPEN' ? 'merge it, then deploy' : made ? 'see how it went' : 'check it again'}
          </span>
          <NextButton next={next} />
        </div>
      ) : null}
      <Composer
        area={area}
        value={text}
        onChange={setText}
        onSend={() => void send()}
        placeholder={ask ? 'Answer in your words…' : mode === 'done' ? 'Ask for more…' : 'Tell your agent something…'}
        busy={actions.busy === 'send' || actions.busy === 'answer'}
        disabled={!a.session_id}
        error={actions.error ? plainMessage(actions.error) : null}
      />
      <footer className="iii-cloud-mini-foot">
        {mode === 'done' ? (
          <span />
        ) : (
          <AgentControls host={host} agent={a} chat={false} branch={s.project?.workspace?.branch} />
        )}
        {onChat ? (
          <Button
            variant="ghost"
            onClick={() => {
              if (openChatFor(host, session)) onAway()
            }}
          >
            Open full chat
            <Maximize2 aria-hidden />
          </Button>
        ) : null}
      </footer>
    </Frame>
  )
}
