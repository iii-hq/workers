import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  Eyebrow,
  Badge,
  Input,
  StatusPanel,
} from '@iii-dev/console-ui'
import {
  CircleHelp,
  CircleX,
  Gauge,
  Hand,
  Shield,
  Unplug,
} from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import { respond } from './api'
import { answersOf, askedBy, askOf } from './approval'
import { AskWords, CommandList, SendsView } from './approval-view'
import { answerHeadline, whyNotSent, whyNotTaken } from './api-company'
import { askingOf, questionText, rowNote } from './company'
import { nameOfWork } from './first'
import { Button } from './held'
import { countWords, forget, questionsOf, severalOf, useGiven } from './questions'
import { QuestionSet } from './questions-view'
import { activityWord, attentionKindWord, type QueueEntry } from './model'
import { useInPlace } from './still'
import { useSwap } from './swap'
import { PinMark } from './ui'
import { previewOf } from './model'
import type { AttentionAction, AttentionItem, ChannelRow, PreviewRequest } from './types'
import type { Host } from '@iii-dev/console-ui'

const KIND_ICON = {
  approval: Shield,
  question: CircleHelp,
  failure: CircleX,
  resource_warning: Gauge,
  orphan: Unplug,
  action_required: Hand,
} as const

const LOCAL_ACTIONS = new Set(['inspect', 'open', 'open_session', 'review_resources'])

/** Actions that only take the person somewhere else on this page. */
export function isNavigation(action: AttentionAction): boolean {
  return LOCAL_ACTIONS.has(action.id)
}

export interface QueueHandlers {
  host: Host
  onInspect: (activityId: string) => void
  onResources: () => void
  /** Restart opens the same preview as Stop, with the person's confirmation. */
  onPreview: (request: PreviewRequest) => void
  /** The chat of the work: the whole call is there. */
  onOpenChat: (activity: { id: string }) => void
  onChanged: () => void
  projectName: (projectId: string | null) => string | null
  /** The channels, to say who receives now beside who asks to. */
  channels?: readonly ChannelRow[] | null
}

type Feedback = { tone: 'alert' | 'warn'; text: string }

/** The answer a card's action needs from the person, asked in a dialog. */
function AnswerDialog({
  item,
  work,
  action,
  host,
  onClose,
  onDone,
}: {
  item: AttentionItem
  /** The name of the work that asks. */
  work: string
  action: AttentionAction
  host: Host
  onClose: () => void
  onDone: (feedback: Feedback | null) => void
}) {
  const [text, setText] = useState('')
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const options = action.input?.options ?? []
  const asked = questionsOf(action)
  const [given, give] = useGiven(item.id, asked)
  const send = async (input: unknown) => {
    setBusy(true)
    setProblem(null)
    try {
      const answer = await respond(host.iii, item.id, action.id, input)
      if (answer.status === 'completed') {
        forget(item.id)
        onDone(null)
      } else {
        setProblem(whyNotTaken(item, answer, 'The session did not take the answer.'))
      }
    } catch (cause) {
      setProblem(whyNotSent(item, cause))
    } finally {
      setBusy(false)
    }
  }
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent>
        <DialogTitle>{asked ? work : (item.title ?? 'Answer')}</DialogTitle>
        <DialogDescription>{asked ? countWords(asked) : (item.description ?? 'Your answer goes to the session that asked.')}</DialogDescription>
        <div className="cp-ui-answer">
          {asked ? (
            <QuestionSet asked={asked} given={given} busy={busy} refused={problem} onGive={give} onSend={(input) => void send(input)} />
          ) : action.input?.type === 'choice' && options.length > 0 ? (
            <div className="cp-ui-choices" role="group" aria-label="Choices">
              {options.map((option) => (
                <Button acts key={option} variant="secondary" disabled={busy} onClick={() => void send(option)}>
                  {option}
                </Button>
              ))}
            </div>
          ) : (
            <form
              className="cp-ui-answer-form"
              onSubmit={(event) => {
                event.preventDefault()
                if (text.trim()) void send(text.trim())
              }}
            >
              <Input aria-label="Your answer" value={text} onChange={setText} autoFocus />
              <Button acts type="submit" variant="primary" disabled={busy || !text.trim()}>
                Send answer
              </Button>
            </form>
          )}
          {problem && !asked && <StatusPanel variant="alert" headline={answerHeadline(problem)} detail={problem} />}
        </div>
      </DialogContent>
    </Dialog>
  )
}

export function QueueCard({ entry, big, over = false, handlers }: { entry: QueueEntry; big: boolean; /** It closed under a hand: the card keeps its place and offers nothing. */ over?: boolean; handlers: QueueHandlers }) {
  const { item, activity } = entry
  const Icon = KIND_ICON[item.kind as keyof typeof KIND_ICON] ?? Hand
  const [busy, setBusy] = useState<string | null>(null)
  const [feedback, setFeedback] = useState<Feedback | null>(null)
  const [asking, setAsking] = useState<AttentionAction | null>(null)
  const [listed, setListed] = useState(false)
  const { agrees, dialog } = useSwap(handlers.host)
  const label = activityWord(item, activity)
  // The title of several questions is the first of them.
  const name = severalOf(item) ? questionText(item) : (item.title ?? activity?.name ?? 'Needs you')
  const ask = askOf(item)
  // What is approved is read whole.
  const whole = item.kind === 'approval'
  const note = rowNote(item, handlers.channels)
  const run = async (action: AttentionAction) => {
    if (action.id === 'open_chat') {
      if (item.activity_id) handlers.onOpenChat({ id: item.activity_id })
      return
    }
    if (action.id === 'see_list') return setListed((open) => !open)
    if (isNavigation(action)) {
      if (action.id === 'review_resources') handlers.onResources()
      else if (item.activity_id) handlers.onInspect(item.activity_id)
      return
    }
    const asked = previewOf(item, action)
    if (asked) {
      handlers.onPreview({ ...asked, title: activity?.name ?? name })
      return
    }
    if (action.input) {
      setAsking(action)
      return
    }
    setBusy(action.id)
    setFeedback(null)
    try {
      if (action.id === 'accept' && askingOf(item) && !(await agrees(item.id))) return
      const answer = await respond(handlers.host.iii, item.id, action.id)
      if (answer.status !== 'completed') {
        setFeedback({ tone: 'alert', text: whyNotTaken(item, answer, 'It was not applied.') })
      } else handlers.onChanged()
    } catch (cause) {
      setFeedback({ tone: 'alert', text: whyNotSent(item, cause) })
    } finally {
      setBusy(null)
    }
  }
  const actions = answersOf(item).slice(0, 3)
  // The first thing that changes something leads; looking at it is never the lead.
  const primary = Math.max(0, actions.findIndex((a) => !isNavigation(a) && a.style !== 'danger' && a.id !== 'dismiss'))
  return (
    <div className={`cp-ui-qc ${big ? 'is-big' : ''} is-${entry.tone}`} role="listitem">
      <div className="cp-ui-qc-h">
        <span className={`cp-ui-qt is-${entry.tone}`}>
          <Icon size={16} />
        </span>
        <div className="cp-ui-li-x">
          <span className="cp-ui-qk">
            {attentionKindWord(item.kind)}
            {over ? ' · no longer waits for you' : !ask && label ? ` · ${label}` : ''}
          </span>
          {ask ? (
            <span className="cp-ui-qn is-ask">
              <b>{askedBy(item, nameOfWork(item, activity))}</b> <AskWords ask={ask} />
            </span>
          ) : (
            <span className={`cp-ui-qn ${whole ? 'is-ask' : ''}`}>{whole ? <b>{name}</b> : name}</span>
          )}
          {!ask && item.kind === 'approval' && item.description && <span className="cp-ui-qk">{item.description}</span>}
        </div>
        <PinMark n={entry.pin} tone={entry.tone} />
      </div>
      {feedback ? <p className="cp-ui-qfeed is-alert">{feedback.text}</p> : note && <p className="cp-ui-qfeed">{note}</p>}
      {actions.length > 0 && (
        <div className="cp-ui-qc-a">
          {actions.map((action, index) => (
            <Button
              acts={!action.open && action.id !== 'open_chat' && action.id !== 'see_list'}
              aria-expanded={action.id === 'see_list' ? listed : undefined}
              key={action.id}
              size="sm"
              variant={big && index === primary ? 'primary' : action.style === 'danger' ? 'ghost' : 'secondary'}
              disabled={over || busy != null}
              onClick={() => void run(action)}
            >
              {listed && action.id === 'see_list' ? 'Show less' : action.label}
            </Button>
          ))}
        </div>
      )}
      <SendsView item={item} whole={listed} />
      {listed && !item.asked?.sends && <CommandList host={handlers.host} item={item} projectName={handlers.projectName} />}
      {dialog}
      {asking && (
        <AnswerDialog
          item={item}
          work={nameOfWork(item, activity)}
          action={asking}
          host={handlers.host}
          onClose={() => setAsking(null)}
          onDone={() => {
            setAsking(null)
            handlers.onChanged()
          }}
        />
      )}
    </div>
  )
}

/** Everything that waits, whole: what is critical before the messages, and the rest after them. */
export function AttentionCards({ entries: open, handlers, children }: { entries: readonly QueueEntry[]; handlers: QueueHandlers; children?: ReactNode }) {
  const entries = useInPlace(open, { id: (e) => e.item.id, left: (e) => e })
  const cards = (label: string, some: readonly QueueEntry[]) =>
    some.length > 0 && (
      <div className="cp-ui-q is-all" role="list" aria-label={label}>
        {some.map((entry) => (
          <QueueCard key={entry.item.id} entry={entry} big={entry.pin === 1 && entry.tone === 'fail'} over={!open.some((o) => o.item.id === entry.item.id)} handlers={handlers} />
        ))}
      </div>
    )
  const critical = (e: QueueEntry) => e.item.severity === 'critical'
  return (
    <>
      {cards('Critical', entries.filter(critical))}
      {children}
      {cards('Needs you', entries.filter((e) => !critical(e)))}
    </>
  )
}

/** "Needs you": the most urgent items as cards, each tied by its pin to its node on the map. */
export function NeedsYou({
  shown,
  more,
  total,
  handlers,
  onOpenAttention,
}: {
  shown: QueueEntry[]
  more: number
  total: number
  handlers: QueueHandlers
  onOpenAttention: () => void
}) {
  if (shown.length === 0) return null
  return (
    <section className="cp-ui-needs" aria-label="Needs you">
      <div className="cp-ui-hrow">
        <Eyebrow>Needs you</Eyebrow>
        <Badge variant="warn">{total}</Badge>
        <Button className="cp-ui-sp" variant="ghost" size="sm" onClick={onOpenAttention}>
          Open Attention
        </Button>
      </div>
      <div className="cp-ui-q" role="list" aria-label="Needs you, most urgent first">
        {shown.map((entry, index) => (
          <QueueCard key={entry.item.id} entry={entry} big={index === 0 && entry.tone === 'fail'} handlers={handlers} />
        ))}
        {more > 0 && (
          <button type="button" className="cp-ui-qmore" onClick={onOpenAttention}>
            +{more} in Attention
          </button>
        )}
      </div>
    </section>
  )
}

