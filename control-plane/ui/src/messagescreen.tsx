/**
 * The message screen (design/mensagens.md §2, §3, §6): a drill-in of Work with the thread and the answer box on
 * the left and the project's context on the right (one column with a switch below 900). It reads
 * `control-plane::messages::thread` (A24 + A30) and answers through `attention::respond` on the open item
 * (A26), then through `messages::send` once the item is closed.
 */

import {
  Breadcrumb,
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Eyebrow,
  IconButton,
  Kbd,
  SegmentedControl,
  ShadcnTextarea,
  Skeleton,
  StatusDot,
  StatusPanel,
} from '@iii-dev/console-ui'
import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { ArrowLeft, Ban, Bot, Check, ExternalLink, LoaderCircle, PenLine, RefreshCw, Send, Sparkles, Square, Unplug } from '@iii-workers/icons'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { fetchThread, respond, sendToThread } from './api'
import { fetchChannels } from './api-company'
import { channelWord } from './company'
import { useRead } from './live'
import { useWidth } from './media'
import { ChannelGlyph, PersonAvatar, ProjectPicker } from './messages'
import {
  agentBar,
  answerEvent,
  boxState,
  type BoxState,
  briefBullets,
  briefState,
  bubbles,
  canSend,
  channelDown,
  contextState,
  howWords,
  initialOf,
  isMessageChannel,
  lineText,
  isAnswered,
  isRefusal,
  placeholder,
  refusalCode,
  refusalWords,
  sendsAsLine,
  sentFoot,
  ticketColumnWord,
  toMs,
  waitWord,
  whereWords,
} from './model-messages'
import { LIVE_EVENTS } from './api'
import type { ProjectRow, RefusalCode, ThreadAnswer } from './types'

export interface MessageScreenProps {
  host: Host
  threadId: string
  /** Start with the agent drafting (the Draft button of the row). */
  startDraft: boolean
  projects: readonly ProjectRow[]
  now: number
  onBack: () => void
  /** The work list must read again (the item closed, the count changed). */
  onChanged: () => void
  onOpenChannel: (threadActivityId: string | null) => void
  /** "Show in Work": the project's work. */
  onShowInWork: (projectId: string) => void
  onOpenHistory: () => void
  onOpenBoard: () => void
  /** Sharing › Channels, to link a Slack user. */
  onOpenChannels: () => void
}

const POLL_MS = 1500

// --- the thread ----------------------------------------------------------------------------------------------

function ThreadHeader({ t, onOpenChannel, menu }: { t: ThreadAnswer; onOpenChannel: () => void; menu: React.ReactNode }) {
  const channel = isMessageChannel(t.channel) ? t.channel : null
  const who = t.from?.label ?? 'Someone'
  const where = whereWords(channel, t.where)
  const about = t.project ? `about ${t.project.name}` : 'not about a project'
  const channelName = channel ? channelWord(channel) : 'the channel'
  const place = channel === 'email' ? `Email · ${t.where?.label ?? ''}` : channel === 'slack' ? `In ${where} · Slack` : channelName
  return (
    <header className="cp-ms-th">
      <PersonAvatar name={who} channel={channel} size={36} />
      <span className="cp-ms-th-t">
        <b className="cp-ui-weight">{who}</b>
        <span className="cp-ui-meta cp-ui-trunc">
          {place} · {about}
        </span>
      </span>
      <Button className="cp-ui-sp" size="sm" variant="ghost" onClick={onOpenChannel}>
        Open in {channelName}
        <ExternalLink size={16} />
      </Button>
      {menu}
    </header>
  )
}

function Thread({ t, now, pendingAgent }: { t: ThreadAnswer; now: number; pendingAgent: boolean }) {
  const channel = isMessageChannel(t.channel) ? t.channel : null
  const list = bubbles(t.messages, t.item_id != null)
  const event = answerEvent(t.messages, channel, t.item_id != null)
  const end = useRef<HTMLDivElement>(null)
  useEffect(() => {
    end.current?.scrollIntoView({ block: 'end' })
  }, [t.messages.length, pendingAgent])
  const waitsFrom = list.find((b) => b.waiting)
  return (
    <div className="cp-ms-msgs" role="log" aria-label="The conversation">
      <span className="cp-ms-day">Today</span>
      {list.map((b) => (
        <div key={b.id} className={`cp-ms-b ${b.mine ? 'is-mine' : ''} ${b.earlier ? 'is-earlier' : ''}`}>
          {b === waitsFrom && <span className="cp-ms-waits">Waits for your answer · {waitWord(b.at, now)}</span>}
          <span className="cp-ms-b-h cp-ui-meta">
            <b className="cp-ui-weight">{b.who}</b>
            {b.at != null && <span>{waitWord(b.at, now)}</span>}
          </span>
          <span className={`cp-ms-bub ${b.mine ? 'is-mine' : ''} ${b.agent ? 'is-agent' : ''} ${b.waiting ? 'is-waiting' : ''}`}>{b.text}</span>
          {b.mine && (
            <span className="cp-ms-foot cp-ui-meta">
              <Check size={16} aria-hidden="true" />
              {sentFoot(b, channel)}
            </span>
          )}
        </div>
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
  who: string
}) {
  const channel = isMessageChannel(t.channel) ? t.channel : null
  const channelName = channel ? channelWord(channel) : 'the channel'
  const line = sendsAsLine(channel, t.reply_as, whereWords(channel, t.where), who)
  const answered = isAnswered(t.messages)
  const bar = state === 'agent_answering' || state === 'answered_by_agent' ? agentBar(state, who, channel) : null
  const ok = canSend(state, text, sending)
  const words = refusal?.code ? refusalWords(refusal.code, channel) : null
  const send = (
    <Button size="sm" variant="primary" disabled={!ok} onClick={onSend}>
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
              <Button size="sm" variant="secondary" disabled={!ok} onClick={onSend}>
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
            <Button size="sm" variant="secondary" onClick={onRetryDraft}>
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
          <ul className="cp-ms-steps" aria-label="What the agent is doing">
            <li className="is-done">
              <Check size={16} aria-hidden="true" />
              Read the thread with {who}
            </li>
            <li className="is-now" aria-current="step">
              <LoaderCircle size={16} className="iii-ui-spin" aria-hidden="true" />
              Reading {t.project?.name ?? 'the project'}: its work, tickets and recent changes
            </li>
            <li className="is-next">
              <PenLine size={16} aria-hidden="true" />
              Write a draft for you to edit
            </li>
          </ul>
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
                Draft by the agent · edit it like your own
              </span>
              <Button size="sm" variant="ghost" onClick={onDiscard}>
                Discard
              </Button>
              <Button size="sm" variant="ghost" onClick={onDraft}>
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
              <Button size="sm" variant="ghost" onClick={onDraft} disabled={!hasItem}>
                <Sparkles size={16} />
                Draft with agent
              </Button>
              <Button size="sm" variant="ghost" onClick={onAgent} disabled={!hasItem}>
                <Bot size={16} />
                Let the agent answer
              </Button>
              <span className="cp-ms-bf-r cp-ui-sp">
                <Kbd>⌘↵</Kbd>
                {send}
              </span>
            </>
          )}
        </div>
      </div>
    </div>
  )
}

// --- the context column (2.1) ------------------------------------------------------------------------------------

function Section({ label, count, link, onLink, children }: { label: string; count?: number | null; link: string; onLink: () => void; children: React.ReactNode }) {
  return (
    <section className="cp-ms-sec" aria-label={label}>
      <div className="cp-ms-sec-h">
        <Eyebrow>
          {label}
          {count != null ? ` · ${count}` : ''}
        </Eyebrow>
        <button type="button" className="cp-wk-link cp-ui-sp" onClick={onLink}>
          {link}
        </button>
      </div>
      {children}
    </section>
  )
}

const STATE_TONE: Record<string, 'accent' | 'warn' | 'alert' | 'ghost'> = { running: 'accent', waiting: 'warn', failed: 'alert' }

function ContextColumn({
  t,
  projects,
  now,
  withSuggestion,
  onUseDraft,
  onPick,
  onShowInWork,
  onOpenHistory,
  onOpenBoard,
  onRetry,
  moving,
}: {
  t: ThreadAnswer
  projects: readonly ProjectRow[]
  now: number
  withSuggestion: boolean
  onUseDraft: (text: string) => void
  onPick: (projectId: string | null) => void
  onShowInWork: (projectId: string) => void
  onOpenHistory: () => void
  onOpenBoard: () => void
  onRetry: () => void
  moving: boolean
}) {
  const state = contextState(t)
  const brief = briefState(t)
  const project = t.project
  const ctx = t.context
  const dash = <p className="cp-ui-meta">—</p>
  const header = (
    <header className="cp-ms-ch">
      <span className={`cp-ms-mark ${project ? '' : 'is-none'}`} aria-hidden="true">
        {project ? initialOf(project.name) : <Ban size={16} />}
      </span>
      <b className="cp-ui-weight cp-ui-trunc">{project ? project.name : 'No project'}</b>
      <span className="cp-ui-meta cp-ui-trunc">{project ? '· what this message is about' : ''}</span>
      <span className="cp-ui-sp">
        <ProjectPicker
          projects={projects}
          current={project ?? null}
          title="Move this message to"
          triggerLabel="Change the project"
          triggerClass="cp-ms-change"
          onPick={onPick}
          disabled={moving}
          trigger={<>Change</>}
        />
      </span>
    </header>
  )
  if (state === 'none') {
    return (
      <aside className="cp-ms-ctx" aria-label="The project">
        {header}
        <div className="cp-ms-cb">
          <StatusPanel
            variant="info"
            icon={<Ban size={16} />}
            headline="Not about a project"
            detail="You answer without a project's context. Pick one if this is about a project after all."
            action={
              <ProjectPicker projects={projects} current={null} title="What is this message about?" triggerLabel="Pick a project" triggerClass="cp-ms-pickbtn" onPick={onPick} trigger={<>Pick a project</>} />
            }
          />
        </div>
      </aside>
    )
  }
  const suggestion = t.draft ?? null
  return (
    <aside className="cp-ms-ctx" aria-label={`${project?.name ?? 'The project'}`}>
      {header}
      <div className="cp-ms-cb">
        {state === 'unreadable' && (
          <StatusPanel
            variant="warn"
            headline={`${project?.name}'s context can't be read now`}
            detail="The thread is all here and you can answer. Its brief, runs and tickets come back when the project's workers answer."
            action={
              <Button size="sm" variant="secondary" onClick={onRetry}>
                Try again
              </Button>
            }
          />
        )}
        <div className="cp-ms-brief">
          <p className="cp-ms-brief-h">
            <Sparkles size={16} aria-hidden="true" />
            Prepared by the agent when the message arrived
          </p>
          {brief === 'preparing' || (state === 'loading' && brief === 'none') ? (
            <div role="status" aria-label="Preparing a brief">
              <p className="cp-ui-meta">
                <LoaderCircle size={16} className="iii-ui-spin" /> Preparing a brief from {project?.name ?? 'the project'}…
              </p>
              {[92, 78, 60].map((w) => (
                <Skeleton key={w} className="cp-ui-sk" style={{ width: `${w}%`, margin: '8px 0' }} />
              ))}
            </div>
          ) : brief === 'ready' && t.brief ? (
            <ul className="cp-ms-bul">
              {briefBullets(t.brief.text).map((b) => (
                <li key={b}>{b}</li>
              ))}
            </ul>
          ) : brief === 'failed' ? (
            <p className="cp-ui-meta">The agent couldn't prepare a brief this time. The thread and the project's work are below.</p>
          ) : (
            <p className="cp-ui-meta">No brief this time: the agent isn't available, or the project's budget is used up.</p>
          )}
          {withSuggestion && suggestion && (
            <div className="cp-ms-sug">
              <Eyebrow>Suggested answer</Eyebrow>
              <p>{suggestion}</p>
              <Button size="sm" variant="secondary" onClick={() => onUseDraft(suggestion)}>
                <PenLine size={16} />
                Use as draft
              </Button>
            </div>
          )}
        </div>
        {howWords(project?.how) && <p className="cp-ui-meta">{howWords(project?.how)}</p>}
        <Section label="Running now" count={ctx?.running?.length ?? null} link="Show in Work" onLink={() => project && onShowInWork(project.id)}>
          {state === 'loading' ? (
            <Skeleton className="cp-ui-sk" style={{ width: '70%' }} />
          ) : state === 'unreadable' || !ctx ? (
            dash
          ) : (ctx.running ?? []).length === 0 ? (
            <p className="cp-ui-meta">Nothing runs in {project?.name} right now.</p>
          ) : (
            <ul className="cp-ms-rows">
              {(ctx.running ?? []).map((r) => (
                <li key={r.id}>
                  <StatusDot tone={STATE_TONE[r.state] ?? 'accent'} />
                  <span className="cp-ui-weight cp-ui-trunc">{r.label}</span>
                  <span className="cp-ui-faint">{r.state === 'waiting' ? 'Waits for you' : r.state === 'failed' ? 'Failed' : 'Running'}</span>
                </li>
              ))}
            </ul>
          )}
        </Section>
        <Section label="Tickets" count={ctx?.tickets?.length ?? null} link="Open board" onLink={onOpenBoard}>
          {state === 'loading' ? (
            <Skeleton className="cp-ui-sk" style={{ width: '60%' }} />
          ) : state === 'unreadable' || !ctx || ctx.unread?.includes('kanban') ? (
            dash
          ) : (ctx.tickets ?? []).length === 0 ? (
            <p className="cp-ui-meta">No ticket is open about it.</p>
          ) : (
            <ul className="cp-ms-rows">
              {(ctx.tickets ?? []).map((k) => (
                <li key={k.key}>
                  <span className="cp-ui-mono cp-ui-faint">{k.key}</span>
                  <span className="cp-ui-trunc">{k.title}</span>
                  <span className="cp-ui-faint cp-ui-sp">{ticketColumnWord(k.status)}</span>
                </li>
              ))}
            </ul>
          )}
        </Section>
        <Section label="Recent changes" link="Open History" onLink={onOpenHistory}>
          {state === 'loading' ? (
            <Skeleton className="cp-ui-sk" style={{ width: '80%' }} />
          ) : state === 'unreadable' || !ctx ? (
            dash
          ) : (ctx.changes ?? []).length === 0 ? (
            <p className="cp-ui-meta">{ctx.unread?.length ? 'Nothing could be read about changes.' : 'Nothing changed lately.'}</p>
          ) : (
            <ul className="cp-ms-rows">
              {(ctx.changes ?? []).map((c) => {
                const at = toMs(c.at)
                return (
                  <li key={`${c.kind}:${c.ref}`}>
                    <span className="cp-ui-mono cp-ui-faint">{c.kind === 'pr' ? `PR ${c.ref}` : c.kind === 'worktree' ? 'Worktree' : 'Ended'}</span>
                    <span className="cp-ui-trunc">{c.label}</span>
                    {at != null && <span className="cp-ui-mono cp-ui-faint cp-ui-sp">{waitWord(at, now)}</span>}
                  </li>
                )
              })}
            </ul>
          )}
        </Section>
      </div>
    </aside>
  )
}

// --- the screen ---------------------------------------------------------------------------------------------------

export function MessageScreen(props: MessageScreenProps) {
  const { host, threadId, projects, now, onBack, onChanged } = props
  const { ref, width } = useWidth()
  const wide = width >= 900
  const [tab, setTab] = useState<'message' | 'project'>('message')
  const read = useCallback(() => fetchThread(host.iii, threadId), [host, threadId])
  const live = useRead(host, `thread:${threadId}`, read, LIVE_EVENTS)
  const t = live.data
  const channels = useRead(host, 'message-channels', useCallback(() => fetchChannels(host.iii), [host]), ['control-plane::on-federation-changed'])

  const [text, setText] = useState('')
  const [fromDraft, setFromDraft] = useState(false)
  const [stopped, setStopped] = useState(false)
  const [asked, setAsked] = useState<{ baseline: string | null; saw: boolean } | null>(null)
  const [agent, setAgent] = useState<'idle' | 'answering' | 'answered'>('idle')
  const agentBase = useRef(0)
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

  // The draft lands in the box, once, unless the person stopped it.
  useEffect(() => {
    if (!asked) return
    if (t?.draft_state === 'preparing' && !asked.saw) setAsked({ ...asked, saw: true })
    if (draftState === 'ready' && t?.draft) {
      if (!stopped) {
        setText(t.draft)
        setFromDraft(true)
      }
      setAsked(null)
    } else if (draftState === 'failed') setAsked(null)
  }, [asked, draftState, stopped, t?.draft, t?.draft_state])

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
    if (t.messages.length > agentBase.current && last?.role === 'agent') {
      setAgent('answered')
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
    if (!itemId) return
    setRefusal(null)
    setStopped(false)
    setFromDraft(false)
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
  }, [host, itemId, t?.draft])

  // The Draft button of the row opens the screen already drafting.
  useEffect(() => {
    if (props.startDraft && itemId && !started.current) {
      started.current = true
      void askDraft()
    }
  }, [props.startDraft, itemId, askDraft])

  const askAgent = async () => {
    if (!itemId || !t) return
    setRefusal(null)
    agentBase.current = t.messages.length
    setAgent('answering')
    try {
      const answer = await respond(host.iii, itemId, 'agent_reply')
      if (isRefusal(answer)) {
        setAgent('idle')
        setRefusal({ code: refusalCode(answer), text: answer.message || "The agent couldn't answer. Nothing was sent." })
      } else live.refresh()
    } catch (cause) {
      setAgent('idle')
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
        setText('')
        setFromDraft(false)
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
  const state = boxState({ channelDown: down, agent, draftState, stopped, text, fromDraft })
  const who = t?.from?.label ?? 'Someone'
  const crumbs = [
    { label: 'Work', onClick: onBack, key: 'work' },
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
        <DropdownMenuItem disabled={!itemId || down} onSelect={() => void askAgent()}>
          Let the agent answer
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={() => props.onOpenChannel(null)}>Open in {channel ? channelWord(channel) : 'the channel'}</DropdownMenuItem>
        <DropdownMenuSeparator />
        <DropdownMenuItem disabled={!itemId} onSelect={() => void dismiss()}>
          Dismiss
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )

  const left =
    t == null ? null : (
      <section className="cp-ms-thread" aria-label={`Conversation with ${who}`}>
        <ThreadHeader t={t} onOpenChannel={() => props.onOpenChannel(null)} menu={menu} />
        {!wide && t.brief && briefState(t) === 'ready' && (
          <div className="cp-ms-brief is-inline">
            <p className="cp-ms-brief-h">
              <Sparkles size={16} aria-hidden="true" />
              Prepared by the agent when the message arrived
            </p>
            <ul className="cp-ms-bul">
              {briefBullets(t.brief.text).map((b) => (
                <li key={b}>{b}</li>
              ))}
            </ul>
          </div>
        )}
        <Thread t={t} now={now} pendingAgent={agent === 'answering'} />
        <AnswerBox
          t={t}
          state={state}
          text={text}
          onText={(v) => {
            setText(v)
            if (v === '') setFromDraft(false)
          }}
          sending={sending}
          refusal={refusal}
          onSend={() => void send()}
          onDraft={() => void askDraft()}
          onAgent={() => void askAgent()}
          onDiscard={() => {
            setText('')
            setFromDraft(false)
          }}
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
          who={who}
        />
      </section>
    )
  const right =
    t == null ? null : (
      <ContextColumn
        t={t}
        projects={projects}
        now={now}
        withSuggestion={wide || tab === 'project'}
        onUseDraft={(v) => {
          setText(v)
          setFromDraft(true)
          setTab('message')
        }}
        onPick={(id) => void move(id)}
        onShowInWork={props.onShowInWork}
        onOpenHistory={props.onOpenHistory}
        onOpenBoard={props.onOpenBoard}
        onRetry={live.refresh}
        moving={moving}
      />
    )

  return (
    <div className="cp-ms-screen" ref={ref}>
      <div className="cp-ui-dt-bar">
        <Button size="md" variant="ghost" onClick={onBack}>
          <ArrowLeft size={16} />
          Work
        </Button>
        <Breadcrumb items={crumbs} aria-label="Where it is" />
      </div>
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
          {left}
          {right}
        </div>
      ) : (
        <div className="cp-ms-one">
          <SegmentedControl<'message' | 'project'>
            aria-label="Message or project"
            variant="radio"
            value={tab}
            onChange={setTab}
            options={[
              { value: 'message', label: 'Message', icon: false as const },
              { value: 'project', label: t.project?.name ?? 'No project', icon: false as const },
            ]}
          />
          {tab === 'message' ? left : right}
        </div>
      )}
    </div>
  )
}
