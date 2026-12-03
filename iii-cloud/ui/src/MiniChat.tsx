// The mini chat, once for the whole page: one small window over every project place (the Check, the Overview, a
// deployment, Logs, Settings...), always there. With no agent it is the pill "Ask your agent…" and a composer that
// starts it; while the agent works it shows its steps, the last lines of its chat and the composer; when it asks, its
// question with the choices as buttons; when it is done, what it made and the next action. What it says of the agent
// comes from agentView (the same words as the bars); the lines and the questions come from `iii-cloud::agent::feed`.
import type { Host } from '@iii-dev/console-ui'
import { Button, Checkbox, IconButton, ShadcnTextarea } from '@iii-dev/console-ui'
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
  Sparkles,
  X,
} from 'lucide-react'
import { type ReactNode, type RefObject, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { AgentControls, StateMark } from './AgentRow'
import { withCheck } from './AutoButton'
import { agentNudge, agentSteps, checkBar, failureBar, isFloating } from './agentView'
import { FOLDER_NOTE, useFolderNote, useLaunch } from './asked'
import { findings, location, needsYou } from './findings'
import { canOpenChat, chatOf, handOff, openChatFor } from './handoff'
import { useActions, useChecking } from './hub'
import { MarkIcon } from './marks'
import { MiniState } from './miniState'
import {
  agentAsks,
  agentOn,
  agentScope,
  isFailedDeploy,
  minutesLabel,
  plainMessage,
  usablePr,
  workingOnIds,
} from './model'
import { StepList, useNow } from './parts'
import type { Route } from './route'
import type { AgentFeed, AgentRun, FeedAsk, FeedLine, Status } from './types'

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
  const value = useMemo(() => ({ open, asks, show }), [open, asks, show])
  return (
    <MiniState.Provider value={value}>
      {children}
      <MiniChat host={host} status={status} go={go} open={open} setOpen={setOpen} focus={focus} />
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
  mark: Parameters<typeof StateMark>[0]['mark'] | null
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
        {mark ? <StateMark mark={mark} /> : null}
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
        (await handOff(host, from, deploy ? 'deploy_fix' : 'ready', deploy, undefined, text.trim(), { auto: true }))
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

function Lines({ lines }: { lines: FeedLine[] }) {
  if (!lines.length) return null
  return (
    <div className="iii-cloud-mini-lines" role="log" aria-label="Its chat">
      {lines.slice(-LINES).map((l) =>
        l.role === 'tool' ? (
          <div key={l.id} className="iii-cloud-mini-tool">
            <FileText aria-hidden />
            <span className="iii-cloud-mono">{l.text}</span>
          </div>
        ) : (
          <div key={l.id} className="iii-cloud-mini-say" data-from={l.role}>
            {l.text}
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
function Active({ host, status: s, go, open, setOpen, focus, onAway, agent: a }: Shared & { agent: AgentRun }) {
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
  const pr = usablePr(s)
  // Done stays until its pull request merges or the person closes it.
  const [closed, setClosed] = usePaneState<boolean>(`iii-cloud:mini:closed:${a.handoff_id}`, false)
  const done = a.state === 'done' || bar?.phase === 'done'
  const mode = done
    ? closed || pr?.state === 'MERGED'
      ? null
      : 'done'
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
      <Idle host={host} status={s} go={go} open={open} setOpen={setOpen} focus={focus} onAway={onAway} />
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
    return <Pill words={pillWords} unread={unread} lead={<StateMark mark={mark} />} onOpen={() => setOpen(true)} />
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
      since={`· ${since}`}
      onMin={() => setOpen(false)}
      onClose={
        mode === 'done'
          ? () => {
              setClosed(true)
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
      <Lines lines={lines} />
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
          <span className="iii-cloud-mini-next">Next: {pr ? 'merge it, then deploy' : 'check it again'}</span>
          <Button variant="primary" onClick={() => go({ at: 'deploy', env: envId })}>
            {pr ? 'Merge and deploy on the Check' : 'Open the Check'}
          </Button>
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
