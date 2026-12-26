/**
 * The message screen (design/mensagens.md §2, §3, §6): a drill-in of Work with the thread and the answer box on
 * the left and the project's context on the right (one column with a switch below 900). It reads
 * `control-plane::messages::thread` (A24 + A30) and answers through `attention::respond` on the open item
 * (A26), then through `messages::send` once the item is closed.
 */

import {
  Breadcrumb,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  IconButton,
  Kbd,
  ShadcnTextarea,
  Skeleton,
  StatusDot,
  StatusPanel,
  useConfirm,
} from '@iii-dev/console-ui'
import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { StepMarker, Steps } from '@iii-dev/native-ui-web/parts'
import { Activity, ArrowLeft, ArrowUp, Ban, Bot, Check, ChevronDown, ExternalLink, GitBranch, GitPullRequest, History, LoaderCircle, RefreshCw, Reply, Send, ShieldAlert, Sparkles, Square, Ticket, Unplug } from '@iii-workers/icons'
import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { type AnswerText, EMPTY, follow, give, isOwn, keepWritten, openDraft, type, writtenIn } from './answer-box'
import { fetchThread, respond, sendToThread } from './api'
import { fetchChannels } from './api-company'
import { cloudKnows, readyReply, upWord } from './cloud-answer'
import { CloudKnowsCard } from './cloud-knows'
import type { CloudView } from './cloud-line'
import { channelWord } from './company'
import type { ProjectChip } from './first'
import { StateRing } from './first-view'
import { Button, DropdownMenuItem, useHeld } from './held'
import { useRead } from './live'
import { useWidth } from './media'
import { ChannelGlyph, PersonAvatar, ProjectPicker } from './messages'
import {
  agentBar,
  answerEvent,
  boxState,
  type BoxState,
  type BriefState,
  briefState,
  bubbles,
  canSend,
  channelDown,
  contextState,
  dayHeads,
  initialOf,
  isMessageChannel,
  lineText,
  marked,
  nowRows,
  type RiskWords,
  riskWords,
  isAnswered,
  isRefusal,
  placeholder,
  refusalCode,
  refusalWords,
  sendsAsLine,
  sentFoot,
  type Shown,
  whereWords,
  withEarlier,
  withNewest,
} from './model-messages'
import { LIVE_EVENTS } from './api'
import { KIND_ICON } from './kinds'
import type { ActivitySummary, ProjectRow, RefusalCode, ThreadAnswer } from './types'
import { Age } from './ui'

export interface MessageScreenProps {
  host: Host
  threadId: string
  /** Start with the agent drafting (the Draft button of the row). */
  startDraft: boolean
  projects: readonly ProjectRow[]
  /** The projects of the first screen, for the ring of the one it is about. */
  chips: readonly ProjectChip[]
  activities: readonly ActivitySummary[]
  /** What a project has live in iii cloud, as its line on the first screen says it. */
  cloudOf: (projectId: string) => CloudView | null
  now: number
  onBack: () => void
  /** The work list must read again (the item closed, the count changed). */
  onChanged: () => void
  onOpenChannel: (threadActivityId: string | null) => void
  /** "Show in Work": the project's work. */
  onShowInWork: (projectId: string) => void
  /** Sharing › Channels, to link a Slack user. */
  onOpenChannels: () => void
}

const POLL_MS = 1500

// --- the thread ----------------------------------------------------------------------------------------------

/** Who wrote and where; on a phone it is the screen's own bar, with the way back. */
function ThreadHeader({ t, onBack, onOpenChannel, menu }: { t: ThreadAnswer; onBack: (() => void) | null; onOpenChannel: () => void; menu: React.ReactNode }) {
  const channel = isMessageChannel(t.channel) ? t.channel : null
  const who = t.from?.label ?? 'Someone'
  const channelName = channel ? channelWord(channel) : 'the channel'
  const where = channel === 'email' ? (t.where?.label ?? channelName) : whereWords(channel, t.where)
  return (
    <header className={`cp-ms-th ${onBack ? 'is-bar' : ''}`}>
      {onBack && (
        <IconButton label="Back to Work" size="md" variant="ghost" onClick={onBack}>
          <ArrowLeft size={16} />
        </IconButton>
      )}
      <PersonAvatar name={who} channel={channel} size={onBack ? 32 : 36} />
      <span className="cp-ms-th-t">
        <b className="cp-ui-trunc">{who}</b>
        <span className="cp-ui-meta cp-ui-trunc">{onBack || where === channelName ? where : `${where} · ${channelName}`}</span>
      </span>
      <span className="cp-ui-sp" />
      {!onBack && (
        <Button size="sm" variant="ghost" onClick={onOpenChannel}>
          Open in {channelName}
          <ExternalLink size={16} />
        </Button>
      )}
      {menu}
    </header>
  )
}

/** The newest message says whether something came: a page of earlier ones changes how many there are, and one read never has more than a hundred. */
const lastId = (t: Pick<ThreadAnswer, 'messages'>): string | null => t.messages.at(-1)?.id ?? null

/** The conversation, live, from its newest message up. `readUp` says `comes` right before a page of earlier ones is drawn. */
function useThread(host: Host, threadId: string) {
  const shown = useRef<Shown | null>(null)
  const [round, setRound] = useState(0)
  const read = useCallback(async () => {
    const t = await fetchThread(host.iii, threadId)
    shown.current = withNewest(shown.current, t)
    return t
  }, [host, threadId])
  const live = useRead(host, `thread:${threadId}`, read, LIVE_EVENTS)
  // biome-ignore lint/correctness/useExhaustiveDependencies: the round says that a page came in above
  const data = useMemo(() => live.data && { ...live.data, ...shown.current }, [live.data, round])
  const readUp = useCallback(async (comes: () => void) => {
    const before = shown.current?.earlier
    if (!before) return
    const page = await fetchThread(host.iii, threadId, before)
    // Read again meanwhile, and it begins elsewhere now: this page has no place.
    if (shown.current?.earlier !== before) return
    shown.current = withEarlier(shown.current, page)
    comes()
    setRound((n) => n + 1)
  }, [host, threadId])
  return { ...live, data, readUp }
}

/** The way up, at the top of what is on screen. */
function EarlierButton({ onRead }: { onRead: () => Promise<void> }) {
  const [phase, setPhase] = useState<'rest' | 'busy' | 'failed'>('rest')
  const read = () => {
    setPhase('busy')
    onRead().then(
      () => setPhase('rest'),
      () => setPhase('failed'),
    )
  }
  return (
    <span className="cp-ms-up" role={phase === 'failed' ? 'alert' : undefined}>
      {phase === 'failed' && <span className="cp-ui-meta">They didn't load.</span>}
      <Button size="sm" variant="secondary" disabled={phase === 'busy'} onClick={read}>
        {phase === 'busy' ? <LoaderCircle size={16} className="iii-ui-spin" /> : <ArrowUp size={16} />}
        {phase === 'failed' ? 'Try again' : 'Load earlier'}
      </Button>
    </span>
  )
}

function Thread({ t, now, pendingAgent, onReadUp }: { t: ThreadAnswer; now: number; pendingAgent: boolean; onReadUp: (comes: () => void) => Promise<void> }) {
  const quotes = briefState(t) === 'ready' ? (t.brief?.risk?.quotes ?? []) : []
  const channel = isMessageChannel(t.channel) ? t.channel : null
  const list = bubbles(t.messages, t.item_id != null)
  const event = answerEvent(t.messages, channel, t.item_id != null)
  const days = dayHeads(list, now)
  const end = useRef<HTMLDivElement>(null)
  // biome-ignore lint/correctness/useExhaustiveDependencies: to the end when something is new there, not when earlier ones load
  useEffect(() => {
    end.current?.scrollIntoView({ block: 'end' })
  }, [lastId(t), pendingAgent])
  // Earlier messages come in above: what the person was reading stays where it was.
  const box = useRef<HTMLDivElement>(null)
  const stay = useRef<{ row: Element; top: number } | null>(null)
  const readUp = () =>
    onReadUp(() => {
      const row = box.current?.querySelector('.cp-ms-b')
      stay.current = row ? { row, top: row.getBoundingClientRect().top } : null
    })
  // biome-ignore lint/correctness/useExhaustiveDependencies: when another message is the first
  useLayoutEffect(() => {
    const { row, top } = stay.current ?? {}
    stay.current = null
    if (!row || top == null || !box.current) return
    const own = getComputedStyle(box.current).overflowY !== 'visible'
    const scroller = own ? box.current : box.current.closest('.cp-ui-pane')
    if (scroller) scroller.scrollTop += row.getBoundingClientRect().top - top
  }, [t.messages[0]?.id])
  const waitsFrom = list.find((b) => b.waiting)
  return (
    <div ref={box} className="cp-ms-msgs" role="log" aria-label="The conversation">
      {t.earlier && <EarlierButton onRead={readUp} />}
      {list.map((b) => (
        <Fragment key={b.id}>
          {days.has(b.id) && <span className="cp-ms-day">{days.get(b.id)}</span>}
          <div className={`cp-ms-b ${b.mine ? 'is-mine' : ''} ${b.earlier ? 'is-earlier' : ''}`}>
            {b === waitsFrom && <span className="iii-ui-eyebrow cp-ms-waits">Waits for your answer · <Age at={b.at} /></span>}
            <span className="cp-ms-b-h cp-ui-meta">
              {!b.mine && <PersonAvatar name={b.who} channel={null} size={22} />}
              <b className="cp-ui-weight">{b.who}</b>
              <Age at={b.at} />
            </span>
            <span className={`cp-ms-bub ${b.mine ? 'is-mine' : ''} ${b.agent ? 'is-agent' : ''} ${b.waiting ? 'is-waiting' : ''}`}>
              {b.mine || quotes.length === 0 ? b.text : marked(b.text, quotes).map((part, i) => (part.hit ? <mark key={i}>{part.text}</mark> : part.text))}
            </span>
            {b.mine && (
              <span className="cp-ms-foot cp-ui-meta">
                <Check size={16} aria-hidden="true" />
                {sentFoot(b, channel)}
              </span>
            )}
          </div>
        </Fragment>
      ))}
      {pendingAgent && (
        <div className="cp-ms-b is-mine" role="status" aria-label="The agent is writing">
          <span className="cp-ms-bub is-agent is-dots" aria-hidden="true">
            <LoaderCircle size={16} className="iii-ui-spin" />
          </span>
        </div>
      )}
      {event && (
        <div className="cp-ms-event" role="status">
          <Check size={16} aria-hidden="true" />
          {event}
        </div>
      )}
      <div ref={end} />
    </div>
  )
}

// --- the box (3.1) ----------------------------------------------------------------------------------------------

function AnswerBox({
  t,
  state,
  text,
  onText,
  sending,
  refusal,
  onSend,
  onDraft,
  onAgent,
  onDiscard,
  onStop,
  onFollowUp,
  onRetryDraft,
  hasItem,
  onLinkSlack,
  onOpenChannel,
  draftFailed,
  left,
  narrow,
  who,
}: {
  t: ThreadAnswer
  state: BoxState
  text: string
  onText: (v: string) => void
  sending: boolean
  refusal: { code: RefusalCode | null; text: string } | null
  onSend: () => void
  onDraft: () => void
  onAgent: () => void
  onDiscard: () => void
  onStop: () => void
  onFollowUp: () => void
  onRetryDraft: () => void
  hasItem: boolean
  onLinkSlack: () => void
  onOpenChannel: () => void
  draftFailed: boolean
  /** The agent was asked to answer, and left its text here instead of sending it. */
  left: boolean
  narrow: boolean
  who: string
}) {
  const channel = isMessageChannel(t.channel) ? t.channel : null
  const channelName = channel ? channelWord(channel) : 'the channel'
  const line = sendsAsLine(channel, t.reply_as, whereWords(channel, t.where), who)
  const answered = isAnswered(t.messages)
  const bar = state === 'agent_answering' || state === 'answered_by_agent' ? agentBar(state, who, channel) : null
  const held = useHeld()
  const ok = canSend(state, text, sending) && !held
  const words = refusal?.code ? refusalWords(refusal.code, channel) : null
  const send = (
    <Button acts size={narrow ? 'lg' : 'sm'} className={narrow ? 'cp-wk-t44' : undefined} variant="primary" disabled={!ok} onClick={onSend}>
      {sending ? <LoaderCircle size={16} className="iii-ui-spin" /> : <Send size={16} />}
      Send
    </Button>
  )
  if (bar) {
    return (
      <div className={`cp-ms-bar ${state === 'answered_by_agent' ? 'is-ok' : ''}`} role="status">
        {state === 'agent_answering' ? <LoaderCircle size={16} className="iii-ui-spin" /> : <Check size={16} />}
        <span className="cp-ms-bar-t">
          <b className="cp-ui-weight">{bar.headline}</b>
          <span className="cp-ui-meta">{bar.detail}</span>
        </span>
        {state === 'answered_by_agent' && (
          <Button className="cp-ui-sp" size="sm" variant="ghost" onClick={onFollowUp}>
            Write a follow-up
          </Button>
        )}
      </div>
    )
  }
  return (
    <div className="cp-ms-boxw">
      {refusal && (
        <StatusPanel
          variant="alert"
          role="alert"
          headline={words?.headline ?? "Didn't send"}
          detail={words?.detail ?? refusal.text}
          action={
            words?.fix === 'link' ? (
              <Button size="sm" variant="secondary" onClick={onLinkSlack}>
                Link {channelName} again
              </Button>
            ) : words?.fix === 'open' ? (
              <Button size="sm" variant="secondary" onClick={onOpenChannel}>
                Open in {channelName}
              </Button>
            ) : (
              <Button acts size="sm" variant="secondary" disabled={!ok} onClick={onSend}>
                Try again
              </Button>
            )
          }
        />
      )}
      {draftFailed && (
        <StatusPanel
          variant="warn"
          headline="The agent couldn't write a draft"
          detail="Nothing was sent. Write the answer yourself, or ask for the draft again."
          action={
            <Button acts size="sm" variant="secondary" onClick={onRetryDraft}>
              Try again
            </Button>
          }
        />
      )}
      <div className="cp-ms-box">
        {state === 'disconnected' ? (
          <div className="cp-ms-sa is-down">
            <Unplug size={16} aria-hidden="true" />
            <span>
              <b className="cp-ui-weight">{channelName} is disconnected</b> · answers can't go out through it
            </span>
          </div>
        ) : (
          <div className={`cp-ms-sa ${line.warn ? 'is-warn' : ''}`}>
            <ChannelGlyph channel={channel} />
            <span aria-label={lineText(line)}>
              {line.parts.map((p, i) => (p.strong ? <b key={i} className="cp-ui-weight">{p.text}</b> : <span key={i}>{p.text}</span>))}
            </span>
            {line.action === 'link_slack' && (
              <Button className="cp-ui-sp" size="sm" variant="ghost" onClick={onLinkSlack}>
                Link your Slack user
              </Button>
            )}
          </div>
        )}
        {state === 'drafting' ? (
          <Steps
            className="cp-ms-steps"
            aria-label="What the agent is doing"
            steps={[
              { title: `Read the thread with ${who}`, state: 'done' },
              { title: `Reading ${t.project?.name ?? 'the project'}: its work, tickets and recent changes`, state: 'active' },
              { title: 'Write a draft for you to edit', state: 'pending' },
            ]}
            marker={(step) => (step.state === 'active' ? <LoaderCircle size={20} className="iii-ui-spin" aria-hidden="true" /> : <StepMarker state={step.state} />)}
          />
        ) : (
          <ShadcnTextarea
            className="cp-ms-ta"
            aria-label="Your answer"
            placeholder={placeholder(answered)}
            value={text}
            rows={3}
            disabled={state === 'disconnected'}
            onChange={(e) => onText(e.target.value)}
            onKeyDown={(e) => {
              if ((e.metaKey || e.ctrlKey) && e.key === 'Enter' && ok) {
                e.preventDefault()
                onSend()
              }
            }}
          />
        )}
        <div className="cp-ms-bf">
          {state === 'drafting' ? (
            <>
              <span className="cp-ui-meta">Nothing is sent until you press Send.</span>
              <span className="cp-ms-bf-r">
                <Button size="sm" variant="secondary" onClick={onStop}>
                  <Square size={16} />
                  Stop drafting
                </Button>
                {send}
              </span>
            </>
          ) : state === 'draft_ready' ? (
            <>
              <span className="cp-ms-draftchip">
                <Sparkles size={16} aria-hidden="true" />
                {left ? 'The agent left this for you to send' : 'Draft by the agent · edit it like your own'}
              </span>
              <Button size="sm" variant="ghost" onClick={onDiscard}>
                Discard
              </Button>
              <Button acts size="sm" variant="ghost" onClick={onDraft}>
                <RefreshCw size={16} />
                Redo
              </Button>
              <span className="cp-ui-sp">{send}</span>
            </>
          ) : state === 'disconnected' ? (
            <>
              <Button size="sm" variant="secondary" onClick={onOpenChannel}>
                Reconnect {channelName}
              </Button>
              <span className="cp-ui-sp">{send}</span>
            </>
          ) : (
            <>
              {narrow ? (
                <>
                  <Button acts size="lg" className="cp-wk-sq" variant="secondary" aria-label="Draft with agent" onClick={onDraft} disabled={!hasItem}>
                    <Sparkles size={16} />
                  </Button>
                  <Button acts size="lg" className="cp-wk-sq" variant="secondary" aria-label="Let the agent answer" onClick={onAgent} disabled={!hasItem}>
                    <Bot size={16} />
                  </Button>
                </>
              ) : (
                <>
                  <Button acts size="sm" variant="ghost" onClick={onDraft} disabled={!hasItem}>
                    <Sparkles size={16} />
                    Draft with agent
                  </Button>
                  <Button acts size="sm" variant="ghost" onClick={onAgent} disabled={!hasItem}>
                    <Bot size={16} />
                    Let the agent answer
                  </Button>
                </>
              )}
              <span className="cp-ms-bf-r cp-ui-sp">
                {!narrow && <Kbd>⌘↵</Kbd>}
                {send}
              </span>
            </>
          )}
        </div>
      </div>
    </div>
  )
}

// --- what the agent says of it (guide 2.6) --------------------------------------------------------------------------

/** The warning at the top of the thread. It folds to its first line, and blocks nothing. */
function RiskBand({ risk, reason }: { risk: RiskWords; reason?: string }) {
  const [open, setOpen] = useState(true)
  return (
    <div className={`cp-ms-riskb is-${risk.tone}`} role="note">
      <button type="button" aria-expanded={reason ? open : undefined} disabled={!reason} onClick={() => setOpen(!open)}>
        <ShieldAlert size={16} aria-hidden="true" />
        <span>{risk.long}</span>
        {reason && <ChevronDown size={16} aria-hidden="true" className={open ? 'is-open' : ''} />}
      </button>
      {reason && open && <p>{reason}</p>}
    </div>
  )
}

const BRIEF_NOTE: Partial<Record<BriefState, string>> = {
  failed: "The agent couldn't prepare a brief this time.",
  skipped: "No brief this time: the agent isn't available, or the project's budget is used up.",
}

/** Three lines, each with its mark: what the person wants, what matters in the project now, what to answer. */
function Brief({ t, who, chip, reply, onUse }: { t: ThreadAnswer; who: string; chip: ProjectChip | null; reply: string | null; onUse: ((reply: string) => void) | null }) {
  const state = briefState(t)
  const b = state === 'ready' ? t.brief : null
  const avatar = <PersonAvatar name={who} channel={t.channel ?? null} size={32} />
  if (state === 'preparing' || (state === 'none' && t.project != null && t.context == null)) {
    return (
      <div className="cp-ms-b3" role="status" aria-label="Preparing a brief">
        {[84, 68, 52].map((w, i) => (
          <div key={w}>
            {i === 0 ? avatar : <Skeleton className="cp-ui-sk" style={{ width: 32, height: 32 }} />}
            <Skeleton className="cp-ui-sk" style={{ width: `${w}%` }} />
          </div>
        ))}
      </div>
    )
  }
  if (!b) return BRIEF_NOTE[state] ? <p className="cp-ui-meta cp-ms-nob">{BRIEF_NOTE[state]}</p> : null
  return (
    <div className="cp-ms-by">
      {/* The lines are its agent's words, and not of who wrote (D-347). */}
      <p className="cp-ui-meta">Your agent</p>
      <div className="cp-ms-b3" role="list" aria-label="Brief">
        {b.wants && (
          <div role="listitem">
            {avatar}
            <span>{b.wants}</span>
          </div>
        )}
        {b.matters && (
          <div role="listitem">
            {chip ? (
              <StateRing counts={chip.counts}>{chip.letter}</StateRing>
            ) : (
              <span className="cp-ms-mark" aria-hidden="true">
                {t.project ? initialOf(t.project.name) : <Ban size={16} />}
              </span>
            )}
            <span>
              {marked(
                b.matters,
                b.facts?.map((f) => f.label),
              ).map((part, i) => (part.hit ? <b key={i}>{part.text}</b> : part.text))}
            </span>
          </div>
        )}
        {reply && (
          <div role="listitem">
            <span className="cp-ms-b3-r" aria-hidden="true">
              <Reply size={16} />
            </span>
            <span>{reply}</span>
            {onUse && (
              <Button size="sm" variant="secondary" className="cp-ms-use" onClick={() => onUse(reply)}>
                Use
              </Button>
            )}
          </div>
        )}
      </div>
    </div>
  )
}

const NOW_ICON = { work: Activity, ticket: Ticket, pr: GitPullRequest, worktree: GitBranch, other: History } as const

/** "Project X now": its work, its tickets and what changed, with a way to all of it. The name changes the project. */
function ProjectNow({
  t,
  projects,
  activities,
  cloud,
  now,
  onPick,
  onShowInWork,
  onRetry,
  moving,
}: {
  t: ThreadAnswer
  projects: readonly ProjectRow[]
  activities: readonly ActivitySummary[]
  cloud: CloudView | null
  now: number
  onPick: (projectId: string | null) => void
  onShowInWork: (projectId: string) => void
  onRetry: () => void
  moving: boolean
}) {
  const held = useHeld()
  const state = contextState(t)
  const project = t.project
  const rows = t.context ? nowRows(t.context, activities, now, (live) => upWord(live, cloud, t.context)) : []
  const name = project?.name ?? 'the project'
  return (
    <section className="cp-ms-now" aria-label={project ? `${project.name} now` : 'The project'}>
      <header>
        <ProjectPicker
          projects={projects}
          current={project ?? null}
          title={project ? 'Move this message to' : 'What is this message about?'}
          triggerLabel={project ? `${project.name} now. Change the project` : 'Pick a project'}
          triggerClass="cp-ms-change"
          onPick={onPick}
          disabled={held || moving || t.item_id == null}
          trigger={
            <>
              <span className="cp-ui-trunc">{project ? `${project.name} now` : 'Not about a project'}</span>
              {t.item_id != null && <ChevronDown size={16} aria-hidden="true" />}
            </>
          }
        />
        {project && (
          <Button size="sm" variant="ghost" onClick={() => onShowInWork(project.id)}>
            Show in Work
          </Button>
        )}
      </header>
      {state === 'none' ? (
        <p className="cp-ui-meta">You answer without a project's context.</p>
      ) : state === 'unreadable' ? (
        <StatusPanel
          variant="warn"
          headline={`${name} can't be read now`}
          detail="The conversation is all here and you can answer."
          action={
            <Button size="sm" variant="secondary" onClick={onRetry}>
              Try again
            </Button>
          }
        />
      ) : state === 'loading' ? (
        <div className="cp-ms-rows" role="status" aria-label={`Reading ${name}`}>
          {[62, 48, 70].map((w) => (
            <Skeleton key={w} className="cp-ui-sk" style={{ width: `${w}%`, margin: '11px 0' }} />
          ))}
        </div>
      ) : rows.length === 0 ? (
        <p className="cp-ui-meta">Nothing runs in {name}, and nothing changed lately.</p>
      ) : (
        <ul className="cp-ms-rows">
          {rows.map((r) => {
            const Icon = r.work ? KIND_ICON[r.work] : NOW_ICON[r.kind]
            return (
              <li key={r.key}>
                <Icon size={16} aria-hidden="true" />
                <b className="cp-ui-trunc">{r.label}</b>
                {(r.word || r.up) && (
                  <span>
                    <StatusDot tone={r.tone} />
                    {[r.word, r.up].filter(Boolean).join(' · ')}
                  </span>
                )}
              </li>
            )
          })}
        </ul>
      )}
    </section>
  )
}

// --- the screen ---------------------------------------------------------------------------------------------------

export function MessageScreen(props: MessageScreenProps) {
  const { host, threadId, projects, now, onBack, onChanged } = props
  const { ref, width } = useWidth()
  const wide = width >= 900
  const live = useThread(host, threadId)
  const t = live.data
  const channels = useRead(host, 'message-channels', useCallback(() => fetchChannels(host.iii), [host]), ['control-plane::on-federation-changed'])

  const [box, setBox] = useState<AnswerText>(() => writtenIn(threadId))
  const { text } = box
  useEffect(() => keepWritten(threadId, box), [threadId, box])
  const { confirm, dialog } = useConfirm()
  const [left, setLeft] = useState(false)
  const [stopped, setStopped] = useState(false)
  const [asked, setAsked] = useState<{ baseline: string | null; saw: boolean } | null>(null)
  const [agent, setAgent] = useState<'idle' | 'answering' | 'answered'>('idle')
  const agentBase = useRef<string | null>(null)
  const [sending, setSending] = useState(false)
  const [refusal, setRefusal] = useState<{ code: RefusalCode | null; text: string } | null>(null)
  const [moving, setMoving] = useState(false)
  const started = useRef(false)

  const itemId = t?.item_id ?? null
  const draftState = useMemo(() => {
    if (asked) {
      if (t?.draft_state === 'failed') return 'failed'
      if (t?.draft_state === 'ready' && (asked.saw || (t.draft ?? null) !== asked.baseline)) return 'ready'
      return 'preparing'
    }
    return t?.draft_state ?? null
  }, [asked, t?.draft_state, t?.draft])

  /** The box has one text: what the person wrote only leaves it when they say so. */
  const mayReplace = async () =>
    !isOwn(box) || (await confirm({ title: 'Replace what you wrote?', description: 'The answer box has one text. Yours goes away.', confirmLabel: 'Replace', cancelLabel: 'Keep mine' }))
  const use = async (value: string, agent: boolean) => {
    if (!(await mayReplace())) return
    setBox(give(value, agent))
    setLeft(false)
  }

  // The draft of what waits is in the box while it is that message's: it goes when it is spent.
  const draft = t ? openDraft(t) : undefined
  const drafted = useRef<string | null>(null)
  useEffect(() => {
    if (draft === undefined || asked || draft === drafted.current) return
    const before = drafted.current
    drafted.current = draft
    if (!stopped) setBox((now) => follow(now, before, draft))
  }, [draft, asked, stopped])

  // The draft lands in the box, once, unless the person stopped it. So does an answer the agent did not send.
  useEffect(() => {
    if (!asked) return
    if (t?.draft_state === 'preparing' && !asked.saw) setAsked({ ...asked, saw: true })
    if (draftState === 'ready' && t?.draft) {
      if (!stopped) {
        drafted.current = t.draft
        setBox(give(t.draft, true))
        setLeft(agent === 'answering')
      }
      setAgent('idle')
      setAsked(null)
    } else if (draftState === 'failed') setAsked(null)
  }, [asked, agent, draftState, stopped, t?.draft, t?.draft_state])

  // While the agent works, the thread is read again.
  const busy = asked != null || agent === 'answering'
  useEffect(() => {
    if (!busy) return
    const id = window.setInterval(() => live.refresh(), POLL_MS)
    return () => window.clearInterval(id)
  }, [busy, live.refresh])

  // The agent's answer showed up in the thread: it is answered.
  useEffect(() => {
    if (agent !== 'answering' || !t) return
    const last = t.messages[t.messages.length - 1]
    if (last?.role === 'agent' && last.id !== agentBase.current) {
      setAgent('answered')
      setAsked(null)
      setBox(EMPTY)
      onChanged()
    }
  }, [agent, t, onChanged])

  // The agent could not write its answer: nothing was sent, and the box is the person's again.
  useEffect(() => {
    if (agent === 'answering' && t?.draft_state === 'failed') {
      setAgent('idle')
      setRefusal({ code: null, text: "The agent couldn't answer. Nothing was sent." })
    }
  }, [agent, t?.draft_state])

  const askDraft = useCallback(async () => {
    if (!itemId || !(await mayReplace())) return
    setRefusal(null)
    setStopped(false)
    setLeft(false)
    setAsked({ baseline: t?.draft ?? null, saw: false })
    try {
      const answer = await respond(host.iii, itemId, 'draft')
      if (isRefusal(answer)) {
        setAsked(null)
        setRefusal({ code: refusalCode(answer), text: answer.message || "The agent didn't take it. Nothing was sent." })
      }
    } catch (cause) {
      setAsked(null)
      setRefusal({ code: null, text: errorMessage(cause) })
    }
  }, [host, itemId, t?.draft, box])

  // The Draft button of the row opens the screen already drafting.
  useEffect(() => {
    if (props.startDraft && itemId && !started.current) {
      started.current = true
      void askDraft()
    }
  }, [props.startDraft, itemId, askDraft])

  const askAgent = async () => {
    if (!itemId || !t || !(await mayReplace())) return
    setRefusal(null)
    agentBase.current = lastId(t)
    setStopped(false)
    setAsked({ baseline: t.draft ?? null, saw: false })
    setAgent('answering')
    try {
      const answer = await respond(host.iii, itemId, 'agent_reply')
      if (isRefusal(answer)) {
        setAgent('idle')
        setAsked(null)
        setRefusal({ code: refusalCode(answer), text: answer.message || "The agent couldn't answer. Nothing was sent." })
      } else live.refresh()
    } catch (cause) {
      setAgent('idle')
      setAsked(null)
      setRefusal({ code: null, text: errorMessage(cause) })
    }
  }

  const send = async () => {
    if (!t || !text.trim()) return
    setSending(true)
    setRefusal(null)
    try {
      const answer = itemId ? await respond(host.iii, itemId, 'reply', { text: text.trim() }) : await sendToThread(host.iii, threadId, text.trim())
      const code = refusalCode(answer)
      if (code || isRefusal(answer)) {
        setRefusal({ code, text: (answer as { message?: string }).message || "It didn't go out. Your text is kept." })
      } else {
        setBox(EMPTY)
        setLeft(false)
        setAgent('idle')
        live.refresh()
        onChanged()
      }
    } catch (cause) {
      setRefusal({ code: null, text: errorMessage(cause) })
    } finally {
      setSending(false)
    }
  }

  const move = async (projectId: string | null) => {
    if (!itemId) return
    setMoving(true)
    setRefusal(null)
    try {
      await respond(host.iii, itemId, 'move', { project_id: projectId })
      live.refresh()
      onChanged()
    } catch (cause) {
      setRefusal({ code: null, text: errorMessage(cause) })
    } finally {
      setMoving(false)
    }
  }

  const dismiss = async () => {
    if (!itemId) return
    try {
      await respond(host.iii, itemId, 'dismiss')
      onChanged()
      onBack()
    } catch (cause) {
      setRefusal({ code: null, text: errorMessage(cause) })
    }
  }

  const channel = isMessageChannel(t?.channel) ? t.channel : null
  const down = channelDown(channels.data, channel)
  const state = boxState({ channelDown: down, agent, draftState, stopped, text, fromDraft: box.agent })
  const who = t?.from?.label ?? 'Someone'
  const crumbs = [
    ...(t?.project ? [{ label: t.project.name, onClick: onBack, key: 'project' }] : []),
    { label: who, key: 'who' },
  ]

  const menu = (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <IconButton label="More actions" size="sm" variant="ghost">
          <span aria-hidden="true">⋯</span>
        </IconButton>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        <DropdownMenuItem acts disabled={!itemId || down} onSelect={() => void askAgent()}>
          Let the agent answer
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={() => props.onOpenChannel(null)}>Open in {channel ? channelWord(channel) : 'the channel'}</DropdownMenuItem>
        <DropdownMenuSeparator />
        <DropdownMenuItem acts disabled={!itemId} onSelect={() => void dismiss()}>
          Dismiss
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )

  const risk = t && briefState(t) === 'ready' ? riskWords(t.brief?.risk?.kind) : null
  const band = risk && <RiskBand risk={risk} reason={t?.brief?.risk?.reason} />
  const canUse = state === 'ready' || state === 'writing' || state === 'draft_ready'
  const cloud = t?.project ? props.cloudOf(t.project.id) : null
  const knows = t && cloudKnows(cloud, t.brief, now, t.from?.label)
  const reply = t && readyReply(t.brief, knows)
  const onUse = canUse ? (text: string) => void use(text, true) : null
  const brief = t && <Brief t={t} who={who} chip={props.chips.find((c) => c.id === t.project?.id) ?? null} reply={reply} onUse={onUse} />
  const known = knows && <CloudKnowsCard knows={knows} reply={reply} text={text} onUse={onUse} />
  const thread =
    t == null ? null : (
      <section className={`cp-ms-thread ${risk?.tone === 'warn' ? 'is-warned' : ''}`} aria-label={`Conversation with ${who}`}>
        <ThreadHeader t={t} onBack={wide ? null : onBack} onOpenChannel={() => props.onOpenChannel(null)} menu={menu} />
        {band}
        {!wide && brief}
        {!wide && known}
        <Thread t={t} now={now} pendingAgent={agent === 'answering'} onReadUp={live.readUp} />
        <AnswerBox
          t={t}
          state={state}
          text={text}
          onText={(v) => setBox((now) => type(now, v))}
          sending={sending}
          refusal={refusal}
          onSend={() => void send()}
          onDraft={() => void askDraft()}
          onAgent={() => void askAgent()}
          onDiscard={() => setBox(EMPTY)}
          onStop={() => {
            setStopped(true)
            setAsked(null)
          }}
          onFollowUp={() => setAgent('idle')}
          onRetryDraft={() => void askDraft()}
          hasItem={itemId != null}
          onLinkSlack={props.onOpenChannels}
          onOpenChannel={() => props.onOpenChannel(null)}
          draftFailed={t.draft_state === 'failed' && asked == null}
          left={left}
          narrow={!wide}
          who={who}
        />
      </section>
    )
  const project = t && <ProjectNow t={t} projects={projects} activities={props.activities} cloud={cloud} now={now} onPick={(id) => void move(id)} onShowInWork={props.onShowInWork} onRetry={live.refresh} moving={moving} />

  return (
    <div className="cp-ms-screen" ref={ref}>
      {(wide || !t) && (
        <div className="cp-ui-dt-bar">
          <Button size="md" variant="ghost" onClick={onBack}>
            <ArrowLeft size={16} />
            Work
          </Button>
          <Breadcrumb items={crumbs} aria-label="Where it is" />
        </div>
      )}
      {live.error && !t ? (
        <StatusPanel
          variant="alert"
          role="alert"
          headline="Couldn't load this conversation"
          detail={`${live.error} Nothing was sent. Your work keeps running.`}
          action={
            <Button size="sm" variant="secondary" onClick={live.refresh}>
              <RefreshCw size={16} />
              Try again
            </Button>
          }
        />
      ) : t == null ? (
        <div className="cp-ms-loading" role="status" aria-label="Loading the conversation">
          <Skeleton className="cp-ui-sk" style={{ width: '40%', height: 16 }} />
          <Skeleton className="cp-ui-sk" style={{ width: '70%', height: 36 }} />
          <Skeleton className="cp-ui-sk" style={{ width: '55%', height: 36 }} />
        </div>
      ) : wide ? (
        <div className="cp-ms-cols">
          {thread}
          <aside className="cp-ms-side" aria-label={t.project?.name ?? 'The project'}>
            {brief}
            {known}
            {project}
          </aside>
        </div>
      ) : (
        <div className="cp-ms-one">
          {thread}
          {project}
        </div>
      )}
      {dialog}
    </div>
  )
}
