import { Badge, Button, Eyebrow, IconButton, Input, StatusDot, StatusPanel } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import {
  Check,
  ChevronUp,
  CircleHelp,
  CircleX,
  Cloud,
  Gauge,
  GitCompareArrows,
  Hand,
  Hash,
  KeyRound,
  LoaderCircle,
  Mail,
  MessageCircle,
  MessageSquare,
  Send,
  Shield,
  Terminal,
  Unplug,
} from '@iii-workers/icons'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { respond } from './api'
import { channelTrail, doneChip, isBrowserKey, isTerminalWait, questionText, terminalAgentWord, terminalWaitText, terminalWentOn } from './company'
import { fetchResolved } from './api'
import { useReducedMotion } from './media'
import { activityWord, previewOf, type QueueEntry, queueEntries } from './model'
import { placeClosed } from './model-work'
import type { QueueHandlers } from './queue'
import { isNavigation } from './queue'
import { type MessageHandlers, MessageRow, MoreMessages, PartLabel } from './messages'
import { isMessageItem, type MessageRowModel, messagePart } from './model-messages'
import type { ActivitySummary, AttentionAction, AttentionItem, PreviewRequest } from './types'

/** What the Needs you panel asks of the page, on top of what the Attention cards ask. */
export interface NeedsHandlers extends QueueHandlers {
  /** Open the terminal beside Activity on the pane of this item or activity. */
  onOpenPane: (target: { activity?: ActivitySummary | null; item?: AttentionItem }) => void
  /** "in Project A ↓": select the row in the tree and scroll to it. */
  onShow: (activityId: string) => void
  /** Review the key of a browser that asks to chat (opens the Allow dialog). */
  onReviewKey: (item: AttentionItem) => void
  projectName: (projectId: string | null) => string | null
  /** The item also went to iii cloud: a shared project, sharing on, an approval or a question. */
  viaCloud?: (item: AttentionItem) => boolean
}

const KIND_ICON = {
  approval: Shield,
  question: CircleHelp,
  failure: CircleX,
  resource_warning: Gauge,
  conflict: GitCompareArrows,
  orphan: Unplug,
  action_required: Hand,
} as const

const CHANNEL_ICON = { slack: Hash, telegram: Send, whatsapp: MessageCircle, email: Mail, cloud: Cloud } as const

/** Small glyphs of each channel the item was also sent to; a refused one shows in alert with "!". */
export function ChannelTrail({ item, viaCloud }: { item: AttentionItem; viaCloud: boolean }) {
  const trail = channelTrail(item.deliveries, viaCloud)
  if (trail.sent.length === 0 && trail.refused.length === 0) return null
  const label = [trail.label, ...trail.refused.map((c) => `${c} refused it`)].filter(Boolean).join('. ')
  return (
    <span className="cp-wk-trail" role="img" aria-label={label}>
      {trail.sent.map((c) => {
        const Icon = CHANNEL_ICON[c as keyof typeof CHANNEL_ICON] ?? MessageSquare
        return <Icon key={c} size={16} />
      })}
      {trail.refused.map((c) => {
        const Icon = CHANNEL_ICON[c as keyof typeof CHANNEL_ICON] ?? MessageSquare
        return (
          <span key={c} className="cp-wk-trail-bad">
            <Icon size={16} />!
          </span>
        )
      })}
    </span>
  )
}

/** The words of a row after its bold subject: "wants to call `fn`", "asks “…”", "failed: …". */
export function rowWords(item: AttentionItem, activity: ActivitySummary | null): { who: string; what: ReactNode; mono: boolean } {
  const who = activityWord(item, activity) ?? 'Something'
  if (isBrowserKey(item)) return { who: 'A browser', what: 'asks to chat with this machine from iii cloud', mono: false }
  if (isTerminalWait(item)) {
    const agent = activity ? terminalAgentWord(activity) : who
    return { who: agent, what: terminalWaitText(agent).slice(agent.length + 1), mono: false }
  }
  switch (item.kind) {
    case 'approval':
      return { who, what: item.subject?.value ? <>wants to call <code className="cp-ui-mono">{item.subject.value}</code></> : (item.title ?? 'wants your approval'), mono: false }
    case 'question':
      return { who, what: `asks “${questionText(item)}”`, mono: false }
    case 'orphan':
      return { who, what: 'orphan: its agent session ended and nothing uses it', mono: false }
    case 'failure':
      return { who, what: item.title ? `failed: ${item.title}` : 'failed', mono: false }
    case 'conflict':
      return { who, what: item.title ?? 'wants a port another project already uses', mono: false }
    default:
      return { who, what: item.title ?? item.description ?? 'needs you', mono: false }
  }
}

type Phase = 'rest' | 'busy' | 'done' | 'leaving'

const VERB: Record<string, string> = { approve: 'Approved', deny: 'Denied', answer: 'Answered', stop: 'Stopped', keep: 'Kept' }

function doneWords(item: AttentionItem, action: AttentionAction | null): { verb: string; text: string } {
  const verb = (action && VERB[action.id]) ?? (item.kind === 'question' ? 'Answered' : 'Done')
  const text = verb === 'Approved' ? 'can call it now' : verb === 'Answered' ? 'got your answer' : verb === 'Denied' ? 'was denied' : verb === 'Stopped' ? 'stopped' : 'done'
  return { verb, text }
}

function Tile({ item, done }: { item: AttentionItem; done: boolean }) {
  const Icon = isBrowserKey(item) ? KeyRound : isTerminalWait(item) ? Terminal : (KIND_ICON[item.kind as keyof typeof KIND_ICON] ?? Hand)
  const tone = done ? 'is-done' : item.severity === 'critical' ? 'is-fail' : item.severity === 'warning' ? 'is-warn' : ''
  return (
    <span className={`cp-wk-tile ${tone}`} aria-hidden="true">
      {done ? <Check size={16} /> : <Icon size={16} />}
    </span>
  )
}

function ageWord(at: number | null, now: number): string {
  if (at == null) return ''
  const m = Math.max(0, Math.round((now - at) / 60000))
  return m < 60 ? `${m} min` : m < 2880 ? `${Math.round(m / 60)} h` : `${Math.round(m / 1440)} d`
}

/** Question expanded in place: the question, a context line, the choices or a field. */
function Expanded({
  item,
  action,
  activity,
  busy,
  refused,
  onSend,
  onCollapse,
  onOpenSession,
}: {
  item: AttentionItem
  action: AttentionAction
  activity: ActivitySummary | null
  busy: boolean
  refused: string | null
  onSend: (text: string) => void
  onCollapse: () => void
  onOpenSession: () => void
}) {
  const [text, setText] = useState('')
  const options = action.input?.options ?? []
  const choices = action.input?.type === 'choice' && options.length > 0
  return (
    <div className="cp-wk-ask">
      <div className="cp-wk-ask-q">{questionText(item)}</div>
      <div className="cp-wk-ask-ctx cp-ui-faint">
        <MessageSquare size={16} />
        Asked while working on {activity?.name ?? 'a session'}
      </div>
      {choices && (
        <div className="cp-ui-hrow" role="group" aria-label="Choices">
          {options.map((o) => (
            <Button key={o} size="sm" variant="secondary" disabled={busy} onClick={() => onSend(o)}>
              {o}
            </Button>
          ))}
        </div>
      )}
      <form
        className="cp-wk-ask-form"
        onSubmit={(e) => {
          e.preventDefault()
          if (text.trim()) onSend(text.trim())
        }}
      >
        <Input aria-label={choices ? 'Or type another answer' : 'Your answer'} placeholder={choices ? 'Or type another answer' : 'Your answer'} value={text} onChange={setText} disabled={busy} />
        <Button type="submit" size="sm" variant="secondary" disabled={busy || !text.trim()}>
          {busy ? (
            <>
              <LoaderCircle size={16} className="iii-ui-spin" />
              Sending
            </>
          ) : choices ? (
            'Send'
          ) : (
            'Send answer'
          )}
        </Button>
        <IconButton label="Collapse" size="sm" variant="ghost" onClick={onCollapse}>
          <ChevronUp size={16} />
        </IconButton>
      </form>
      {refused && (
        <StatusPanel
          variant="alert"
          headline="The answer didn't go through"
          detail={refused}
          action={
            <Button size="sm" variant="secondary" onClick={onOpenSession}>
              Open session
            </Button>
          }
        />
      )}
    </div>
  )
}

/**
 * One row of Needs you (work-B §4, empresa §1.5): kind tile, words, project
 * jump, channel trail, age and the actions. Acting runs rest → busy → done
 * (held) → leaving, then the list refreshes and the row is gone.
 */
export function NeedsYouRow({ entry, handlers, narrow, now }: { entry: QueueEntry; handlers: NeedsHandlers; narrow: boolean; now: number }) {
  const { item, activity } = entry
  const reduced = useReducedMotion()
  const [phase, setPhase] = useState<Phase>('rest')
  const [picked, setPicked] = useState<AttentionAction | null>(null)
  const [expanded, setExpanded] = useState<AttentionAction | null>(null)
  const [problem, setProblem] = useState<string | null>(null)
  const [refused, setRefused] = useState<string | null>(null)
  const timers = useRef<number[]>([])
  useEffect(() => () => timers.current.forEach((t) => window.clearTimeout(t)), [])
  const words = rowWords(item, activity)
  const project = handlers.projectName(item.project_id)
  const finish = (action: AttentionAction | null) => {
    setPicked(action)
    setPhase('done')
    timers.current.push(
      window.setTimeout(() => {
        setPhase('leaving')
        timers.current.push(window.setTimeout(() => handlers.onChanged(), reduced ? 0 : 220))
      }, 1500),
    )
  }
  const act = async (action: AttentionAction, input?: string) => {
    setProblem(null)
    setRefused(null)
    if (isNavigation(action)) {
      if (action.id === 'review_resources') handlers.onResources()
      else if (action.open) handlers.onOpenPane({ activity, item })
      else if (item.activity_id) handlers.onInspect(item.activity_id)
      return
    }
    if (isBrowserKey(item) && action.id === 'review') {
      handlers.onReviewKey(item)
      return
    }
    if (action.open) {
      handlers.onOpenPane({ activity, item })
      return
    }
    const asked = input == null ? previewOf(item, action) : null
    if (asked) {
      handlers.onPreview({ ...asked, title: activity?.name ?? item.title ?? 'this' } as PreviewRequest)
      return
    }
    if (action.input && input == null) {
      setExpanded(action)
      return
    }
    setPhase('busy')
    try {
      const answer = await respond(handlers.host.iii, item.id, action.id, input)
      if (answer.status === 'completed') {
        setExpanded(null)
        if (action.id === 'keep') handlers.onChanged()
        else finish(action)
      } else {
        setPhase('rest')
        if (expanded) setRefused(answer.message || 'The session had already moved on. Nothing was sent; the question is closed.')
        else setProblem(answer.message || 'It was not applied. Nothing changed.')
      }
    } catch (cause) {
      setPhase('rest')
      if (expanded) setRefused(errorMessage(cause))
      else setProblem(errorMessage(cause))
    }
  }

  const done = phase === 'done' || phase === 'leaving'
  const doneText = doneWords(item, picked)
  // A terminal wait offers Open pane, then whatever the item carries (answer, approve: tmux sends the keys).
  const terminalOpen: AttentionAction | undefined = isTerminalWait(item) ? (item.actions.find((a) => a.open) ?? { id: 'open_pane', label: 'Open pane', open: { page_id: 'tmux' } }) : undefined
  const actions: AttentionAction[] = terminalOpen ? [terminalOpen, ...item.actions.filter((a) => !a.open && a.id !== 'inspect')].slice(0, 3) : item.actions.slice(0, 3)
  const lead = Math.max(0, actions.findIndex((a) => !isNavigation(a) && a.style !== 'danger' && a.id !== 'dismiss' && a.id !== 'deny' && a.id !== 'keep'))
  const variant = (a: AttentionAction, i: number) => (i === lead && a.style !== 'danger' ? 'secondary' : 'ghost')
  const busy = phase === 'busy'
  const buttons = done ? (
    <Badge variant="ok">{doneChip(doneText.verb, { origin: 'local', actor: { type: 'user' } })}</Badge>
  ) : (
    actions.map((a, i) => (
      <Button key={a.id} size="sm" variant={variant(a, i)} disabled={busy} onClick={() => void act(a)}>
        {busy && i === lead ? <LoaderCircle size={16} className="iii-ui-spin" /> : null}
        {a.label}
      </Button>
    ))
  )
  const age = <span className="cp-wk-age">{ageWord(item.created_at, now)}</span>
  const jump =
    project && item.activity_id ? (
      <button type="button" className="cp-wk-jump" onClick={() => item.activity_id && handlers.onShow(item.activity_id)}>
        in {project} ↓
      </button>
    ) : null
  const subject = (
    <>
      <b className="cp-ui-weight">{done ? words.who : words.who}</b> <span className="cp-ui-faint cp-wk-what">{done ? doneText.text : words.what}</span>
    </>
  )
  return (
    <div
      role="listitem"
      data-row=""
      data-key={`need:${item.id}`}
      tabIndex={-1}
      className={`cp-wk-need ${narrow ? 'is-narrow' : ''} ${expanded ? 'is-open' : ''} ${phase === 'leaving' ? (reduced ? 'is-gone' : 'is-leaving') : ''}`}
    >
      <div className="cp-wk-need-in">
        <div className="cp-wk-need-l1">
          <Tile item={item} done={done} />
          <span className="cp-wk-need-t">{subject}</span>
          {!narrow && jump}
          {!narrow && <ChannelTrail item={item} viaCloud={handlers.viaCloud?.(item) ?? false} />}
          {isBrowserKey(item) && item.created_at && !narrow ? null : null}
          {!narrow && age}
          {!narrow && <span className="cp-wk-need-a">{buttons}</span>}
          {narrow && (
            <span className="cp-wk-need-r">
              {jump}
              {age}
            </span>
          )}
        </div>
        {narrow && (
          <>
            <div className="cp-wk-need-l2">
              <ChannelTrail item={item} viaCloud={handlers.viaCloud?.(item) ?? false} />
            </div>
            <div className="cp-wk-need-l3">{buttons}</div>
          </>
        )}
        {problem && <p className="cp-wk-note is-alert">{problem}</p>}
        {expanded && !done && (
          <Expanded
            item={item}
            action={expanded}
            activity={activity}
            busy={busy}
            refused={refused}
            onSend={(t) => void act(expanded, t)}
            onCollapse={() => {
              setExpanded(null)
              setRefused(null)
            }}
            onOpenSession={() => item.activity_id && handlers.onInspect(item.activity_id)}
          />
        )}
      </div>
    </div>
  )
}

/** A row that closed by itself while the panel was open: held 1.5 s with where it was answered, then it leaves. */
function ClosedRow({ item, resolved, narrow, leaving, reduced }: { item: AttentionItem; resolved: AttentionItem | null; narrow: boolean; leaving: boolean; reduced: boolean }) {
  const by = resolved?.resolved_by ?? null
  const wentOn = isTerminalWait(item) && terminalWentOn(resolved ?? { resolved_by: null })
  const verb = wentOn ? 'Answered' : item.kind === 'question' ? 'Answered' : item.kind === 'approval' ? 'Approved' : 'Done'
  const chip = wentOn ? 'Answered · Terminal' : doneChip(verb, by)
  const who = activityWord(item, null) ?? 'It'
  return (
    <div role="listitem" className={`cp-wk-need ${narrow ? 'is-narrow' : ''} ${leaving ? (reduced ? 'is-gone' : 'is-leaving') : ''}`}>
      <div className="cp-wk-need-in">
        <div className="cp-wk-need-l1">
          <Tile item={item} done />
          <span className="cp-wk-need-t">
            <b className="cp-ui-weight">{wentOn ? terminalAgentWord({ label: who, name: who }) : who}</b>{' '}
            <span className="cp-ui-faint cp-wk-what">{wentOn ? 'went on' : verb === 'Approved' ? 'can call it now' : 'got your answer'}</span>
          </span>
          <span className="cp-wk-need-a">
            <Badge variant="ok">{chip}</Badge>
          </span>
        </div>
      </div>
    </div>
  )
}

/**
 * The Needs you panel: the first three by severity, a link to the rest. A row
 * the person did not act on here that closes (answered in Slack, a terminal
 * that went on) stays 1.5 s with where it was resolved, then leaves.
 */
export function NeedsYouPanel({
  items,
  activities,
  total,
  handlers,
  narrow,
  now,
  onOpenAttention,
  dim,
  messages,
}: {
  items: AttentionItem[]
  activities: ActivitySummary[]
  total: number
  handlers: NeedsHandlers
  narrow: boolean
  now: number
  onOpenAttention: () => void
  dim?: boolean
  /** The messages that wait, the ones Needs you may show (Q13), and what a row asks of the page. */
  messages?: { rows: MessageRowModel[]; handlers: MessageHandlers; onShowAll: () => void; notice?: React.ReactNode }
}) {
  const reduced = useReducedMotion()
  const visible = items.filter((i) => i.kind !== 'resource_warning' && !isMessageItem(i))
  const { shown, more } = queueEntries(visible, activities, 3)
  const part = messages ? messagePart(messages.rows) : null
  const hasMessages = part != null && part.shown.length > 0
  const [closed, setClosed] = useState<{ item: AttentionItem; resolved: AttentionItem | null; leaving: boolean; at: number }[]>([])
  const seen = useRef<Map<string, { item: AttentionItem; at: number }>>(new Map())
  const timers = useRef<number[]>([])
  useEffect(() => () => timers.current.forEach((t) => window.clearTimeout(t)), [])
  useEffect(() => {
    const now = new Map(shown.map((e, at) => [e.item.id, { item: e.item, at }]))
    const gone = [...seen.current.values()].filter((s) => !now.has(s.item.id) && !visible.some((v) => v.id === s.item.id))
    seen.current = now
    if (gone.length === 0) return
    void fetchResolved(handlers.host.iii)
      .catch(() => [] as AttentionItem[])
      .then((resolved) => {
        for (const { item, at } of gone) {
          const row = { item, at, resolved: resolved.find((r) => r.id === item.id) ?? null, leaving: false }
          setClosed((c) => [...c, row])
          timers.current.push(
            window.setTimeout(() => {
              setClosed((c) => c.map((x) => (x.item.id === item.id ? { ...x, leaving: true } : x)))
              timers.current.push(window.setTimeout(() => setClosed((c) => c.filter((x) => x.item.id !== item.id)), reduced ? 0 : 220))
            }, 1500),
          )
        }
      })
    // The shown list is what changes; `visible` follows it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [items])
  if (shown.length === 0 && closed.length === 0 && !hasMessages) return null
  const both = hasMessages && (shown.length > 0 || closed.length > 0)
  return (
    <section className={`cp-wk-needs ${dim ? 'is-dim' : ''}`} aria-label="Needs you">
      <div className="cp-wk-needs-h">
        <StatusDot tone="warn" pulse />
        <Eyebrow>Needs you</Eyebrow>
        <Badge variant="warn">{total}</Badge>
        <Button className="cp-ui-sp" variant="ghost" size="sm" onClick={onOpenAttention}>
          Open Attention
        </Button>
      </div>
      <div className="cp-wk-needs-b" role="list" aria-label="Needs you, most urgent first">
        {hasMessages && part && messages && (
          <>
            {both && <PartLabel count={messages.rows.length}>Messages</PartLabel>}
            {messages.notice}
            {part.shown.map((p) => (
              <MessageRow key={p.itemId} row={p} handlers={messages.handlers} narrow={narrow} now={now} nameCount />
            ))}
            {part.more && <MoreMessages more={part.more} onShowAll={messages.onShowAll} />}
          </>
        )}
        {both && <PartLabel count={shown.length + more}>Agents and runs</PartLabel>}
        {placeClosed(shown, closed).map((e) =>
          e.type === 'open' ? (
            <NeedsYouRow key={e.value.item.id} entry={e.value} handlers={handlers} narrow={narrow} now={now} />
          ) : (
            <ClosedRow key={`closed:${e.value.item.id}`} item={e.value.item} resolved={e.value.resolved} narrow={narrow} leaving={e.value.leaving} reduced={reduced} />
          ),
        )}
        {more > 0 && (
          <button type="button" className="cp-wk-more" data-row="" data-key="need:more" tabIndex={-1} onClick={onOpenAttention}>
            +{more} more in Attention
          </button>
        )}
      </div>
    </section>
  )
}
