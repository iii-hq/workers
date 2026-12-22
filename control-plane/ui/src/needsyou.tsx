import { Badge, Button, IconButton, Input, StatusPanel } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { Check, ChevronUp, Cloud, Folder, Hash, LoaderCircle, Mail, MessageCircle, MessageSquare, Send, X } from '@iii-workers/icons'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { fetchResolved, respond } from './api'
import { channelTrail, doneChip, isTerminalWait, questionText, terminalWaitText, terminalWentOn } from './company'
import { failedStep, failureWords, nameOfWork, needRows, phoneButtons, type RowButton, rowButtons } from './first'
import { KIND_ICON } from './kinds'
import { useReducedMotion } from './media'
import { previewOf, type QueueEntry, queueEntries } from './model'
import { placeClosed, rowKindOf } from './model-work'
import { type MessageHandlers, MessageRow } from './messages'
import { isMessageItem, type MessageRowModel } from './model-messages'
import type { QueueHandlers } from './queue'
import { isNavigation } from './queue'
import type { ActivitySummary, AttentionAction, AttentionItem, PreviewRequest } from './types'

/** What the Needs you panel asks of the page, on top of what the Attention cards ask. */
export interface NeedsHandlers extends QueueHandlers {
  /** Open the terminal beside Activity on the pane of this item or activity. */
  onOpenPane: (target: { activity?: ActivitySummary | null; item?: AttentionItem }) => void
  /** The project of the row: select the work in the tree and scroll to it. */
  onShow: (activityId: string) => void
  projectName: (projectId: string | null) => string | null
  /** The item also went to iii cloud: a shared project, sharing on, an approval or a question. */
  viaCloud?: (item: AttentionItem) => boolean
}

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

/** The words of a row after its bold name: "wants to call `fn`", "asks “…”", "failed at Step name". */
export function rowWords(item: AttentionItem, activity: ActivitySummary | null, step: string | null = null): { who: string; what: ReactNode } {
  const who = nameOfWork(item, activity)
  if (isTerminalWait(item)) return { who, what: terminalWaitText('').trimStart() }
  switch (item.kind) {
    case 'approval':
      return { who, what: item.subject?.value ? <>wants to call <code>{item.subject.value}</code></> : (item.title ?? 'wants your OK') }
    case 'question':
      return { who, what: item.title || item.description ? <>asks <q>{questionText(item)}</q></> : 'has a question for you' }
    case 'orphan':
      return { who, what: 'kept running after its session ended, and nothing uses it' }
    case 'failure':
      return { who, what: failureWords(item.title, who, step) }
    case 'conflict':
      return { who, what: item.title ?? 'wants a port another project already uses' }
    default:
      return { who, what: item.title ?? item.description ?? 'needs you' }
  }
}

type Phase = 'rest' | 'busy' | 'done' | 'leaving'

const VERB: Record<string, string> = { approve: 'Approved', deny: 'Denied', answer: 'Answered', stop: 'Stopped', keep: 'Kept' }

function doneWords(item: AttentionItem, action: AttentionAction | null): { verb: string; text: string } {
  const verb = (action && VERB[action.id]) ?? (item.kind === 'question' ? 'Answered' : 'Done')
  const text = verb === 'Approved' ? 'can call it now' : verb === 'Answered' ? 'got your answer' : verb === 'Denied' ? 'was denied' : verb === 'Stopped' ? 'stopped' : 'done'
  return { verb, text }
}

/** The work's kind as a square: amber when it waits for the person, red when it is stuck. */
function Tile({ item, activity, done }: { item: AttentionItem; activity: ActivitySummary | null; done: boolean }) {
  const Icon = KIND_ICON[activity ? rowKindOf(activity, null) : item.activity_kind?.startsWith('workflow') ? 'workflow' : 'agent']
  const stuck = item.kind === 'failure' || item.kind === 'orphan'
  return (
    <span className={`cp-wk-tile ${done ? 'is-done' : stuck ? 'is-fail' : 'is-warn'}`} aria-hidden="true">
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
        Asked while working on {nameOfWork(item, activity)}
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
 * One row of Needs you: the work's kind, its name, what it asks, its project,
 * its age and what to do. Acting runs rest → busy → done (held) → leaving,
 * then the list refreshes and the row is gone.
 */
export function NeedsYouRow({ entry, handlers, narrow, now, step }: { entry: QueueEntry; handlers: NeedsHandlers; narrow: boolean; now: number; step: string | null }) {
  const { item, activity } = entry
  const reduced = useReducedMotion()
  const [phase, setPhase] = useState<Phase>('rest')
  const [picked, setPicked] = useState<AttentionAction | null>(null)
  const [expanded, setExpanded] = useState<AttentionAction | null>(null)
  const [problem, setProblem] = useState<string | null>(null)
  const [refused, setRefused] = useState<string | null>(null)
  const timers = useRef<number[]>([])
  useEffect(() => () => timers.current.forEach((t) => window.clearTimeout(t)), [])
  const words = rowWords(item, activity, step)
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
    if (action.open) {
      handlers.onOpenPane({ activity, item })
      return
    }
    const asked = input == null ? previewOf(item, action) : null
    if (asked) {
      handlers.onPreview({ ...asked, title: words.who } as PreviewRequest)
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
  const busy = phase === 'busy'
  const doneBadge = <Badge variant="ok">{doneChip(doneText.verb, { origin: 'local', actor: { type: 'user' } })}</Badge>
  const press = (b: RowButton) => void act(b.action, b.input)
  const open = () => item.activity_id && handlers.onInspect(item.activity_id)
  const what = done ? doneText.text : words.what
  const age = ageWord(item.created_at, now)
  const wide = (
    <div className="cp-wk-need-l1">
      <Tile item={item} activity={activity} done={done} />
      <span className="cp-wk-need-t">
        <b>{words.who}</b> <span className="cp-wk-what">{what}</span>
      </span>
      <ChannelTrail item={item} viaCloud={handlers.viaCloud?.(item) ?? false} />
      {project && (
        <button type="button" className="cp-ms-chip" aria-label={`Show it in ${project}`} disabled={!item.activity_id} onClick={() => item.activity_id && handlers.onShow(item.activity_id)}>
          <Folder size={16} aria-hidden="true" />
          <span className="cp-ui-trunc">{project}</span>
        </button>
      )}
      <span className="cp-wk-age">{age}</span>
      <span className="cp-wk-need-a">
        {done
          ? doneBadge
          : rowButtons(item).map((b, i) => (
              <Button key={b.key} size="sm" className="cp-wk-need-b" variant={i === 0 || b.input != null ? 'secondary' : 'ghost'} disabled={busy} title={b.input} onClick={() => press(b)}>
                {busy && i === 0 ? <LoaderCircle size={16} className="iii-ui-spin" /> : null}
                <span className="cp-ui-trunc">{b.label}</span>
              </Button>
            ))}
      </span>
    </div>
  )
  const phone = (
    <div className="cp-wk-need-ph">
      <Tile item={item} activity={activity} done={done} />
      <button type="button" className="cp-wk-need-x" onClick={open} disabled={!item.activity_id}>
        <span className="cp-wk-need-x1">
          <b>{words.who}</b> <span>{age}</span>
        </span>
        <span className="cp-wk-need-x2 cp-wk-what">{what}</span>
      </button>
      <span className="cp-wk-need-a">
        {done
          ? doneBadge
          : phoneButtons(item).map((b) =>
              b.action.id === 'deny' || b.action.id === 'approve' ? (
                <Button key={b.key} aria-label={b.label} size="lg" className="cp-wk-sq" variant={b.action.id === 'approve' ? 'primary' : 'secondary'} disabled={busy} onClick={() => press(b)}>
                  {b.action.id === 'approve' ? <Check size={16} /> : <X size={16} />}
                </Button>
              ) : (
                <Button key={b.key} size="lg" className="cp-wk-t44" variant="secondary" disabled={busy} onClick={() => press(b)}>
                  {b.label}
                </Button>
              ),
            )}
      </span>
    </div>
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
        {narrow ? phone : wide}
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
  const who = nameOfWork(item, null)
  return (
    <div role="listitem" className={`cp-wk-need ${narrow ? 'is-narrow' : ''} ${leaving ? (reduced ? 'is-gone' : 'is-leaving') : ''}`}>
      <div className="cp-wk-need-in">
        <div className="cp-wk-need-l1">
          <Tile item={item} activity={null} done />
          <span className="cp-wk-need-t">
            <b>{who}</b> <span className="cp-wk-what">{wentOn ? 'went on' : verb === 'Approved' ? 'can call it now' : 'got your answer'}</span>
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
 * The Needs you panel: at most five rows, people first, and "+n more" to the
 * rest. A row the person did not act on here that closes (answered in Slack, a
 * terminal that went on) stays 1.5 s with where it was resolved, then leaves.
 */
export function NeedsYouPanel({
  items,
  messages,
  known,
  total,
  handlers,
  messageHandlers,
  narrow,
  now,
  onOpenAttention,
}: {
  items: AttentionItem[]
  /** The messages that wait (Q13: the ones with a project). */
  messages: MessageRowModel[]
  /** Every activity of the page, finished ones too: a failed run and its step are there. */
  known: ActivitySummary[]
  total: number
  handlers: NeedsHandlers
  messageHandlers: MessageHandlers
  narrow: boolean
  now: number
  onOpenAttention: () => void
}) {
  const reduced = useReducedMotion()
  const visible = items.filter((i) => i.kind !== 'resource_warning' && !isMessageItem(i))
  const { people, entries: shown, more } = needRows(messages, queueEntries(visible, known, visible.length).shown, total)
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
  if (shown.length === 0 && closed.length === 0 && people.length === 0) return null
  return (
    <section className="cp-wk-needs is-waiting" aria-label="Needs you">
      <div className="cp-wk-needs-h">
        <span>Needs you</span>
        <span className="cp-wk-needs-n">{total}</span>
        {more > 0 && (
          <Button className="cp-ui-sp" variant="ghost" size="sm" aria-label={`Show ${more} more in Attention`} onClick={onOpenAttention}>
            +{more} more
          </Button>
        )}
      </div>
      <div className="cp-wk-needs-b" role="list" aria-label="Needs you, most urgent first">
        {people.map((p) => (
          <MessageRow key={p.itemId} row={p} handlers={messageHandlers} narrow={narrow} now={now} nameCount />
        ))}
        {placeClosed(shown, closed).map((e) =>
          e.type === 'open' ? (
            <NeedsYouRow key={e.value.item.id} entry={e.value} handlers={handlers} narrow={narrow} now={now} step={e.value.item.kind === 'failure' ? failedStep(e.value.activity, known) : null} />
          ) : (
            <ClosedRow key={`closed:${e.value.item.id}`} item={e.value.item} resolved={e.value.resolved} narrow={narrow} leaving={e.value.leaving} reduced={reduced} />
          ),
        )}
      </div>
    </section>
  )
}
