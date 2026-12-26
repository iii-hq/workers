import { Badge, DropdownMenu, DropdownMenuContent, DropdownMenuTrigger, IconButton, Input, StatusPanel } from '@iii-dev/console-ui'
import { Check, ChevronUp, Cloud, Ellipsis, Folder, Hash, Laptop, LoaderCircle, Mail, MessageCircle, MessageSquare, Send, X } from '@iii-workers/icons'
import { type ReactNode, useContext, useEffect, useRef, useState } from 'react'
import { Acting } from './acting'
import { answersOf, askedBy, askOf, SEE_ALL } from './approval'
import { AskWords, CommandList, SendsView } from './approval-view'
import { fetchRecords, respond } from './api'
import { answerHeadline, whyNotSent, whyNotTaken } from './api-company'
import { askingOf, channelTrail, closedWords, commitsOf, doneWords, isTerminalWait, questionText, rowNote, terminalWaitText } from './company'
import { deployHint, type Fix, fixNote, fixTitle, isChanging } from './fix-ready'
import { FixRow } from './fix-ready-view'
import { afterName, asks, failedStep, failureWords, isAboutChannel, nameOfWork, needRows, opens, phoneButtons, type RowButton, rowButtons } from './first'
import { Button, DropdownMenuItem } from './held'
import { KIND_ICON } from './kinds'
import { useReducedMotion } from './media'
import { previewOf, type QueueEntry, queueEntries } from './model'
import { placeClosed, rowKindOf } from './model-work'
import { type MessageHandlers, MessageRow } from './messages'
import { isMessageItem, type MessageRowModel } from './model-messages'
import { allLeft, countWords, forget, LEFT, LEFT_WHAT, questionsOf, said, severalOf, useGiven } from './questions'
import { QuestionSet } from './questions-view'
import type { QueueHandlers } from './queue'
import { isNavigation } from './queue'
import { Hand, useInPlace, useLeaving } from './still'
import { useSwap } from './swap'
import type { ActivitySummary, AttentionAction, AttentionItem, PreviewRequest } from './types'
import { Age } from './ui'

/** What the Needs you panel asks of the page, on top of what the Attention cards ask. */
export interface NeedsHandlers extends QueueHandlers {
  /** Open the terminal beside Activity on the pane of this item or activity. */
  onOpenPane: (target: { activity?: ActivitySummary | null; item?: AttentionItem }) => void
  /** The project of the row: select the work in the tree and scroll to it. */
  onShow: (activityId: string) => void
  /** The item also went to iii cloud: a shared project, sharing on, an approval or a question. */
  viaCloud?: (item: AttentionItem) => boolean
  /** The fix an item is about: ready, when what it changed is known, or with its agent on what the person wrote. */
  fixOf?: (item: AttentionItem) => Fix | null
  /** The fixes with their agent on a message, which wait for nobody: the machine has no item of them. */
  changing?: AttentionItem[]
  /** This machine, by its name. */
  machineName?: string | null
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
    case 'approval': {
      const ask = askOf(item)
      const by = askedBy(item, who)
      return { who: by, what: ask ? <AskWords ask={ask} /> : [item.title ? afterName(item.title, by) : 'wants your OK', item.description].filter(Boolean).join('. ') }
    }
    case 'question':
      if (severalOf(item)) return { who, what: <>asks <span className="cp-ap-w">{questionText(item)}</span></> }
      return { who, what: item.title || item.description ? <>asks <q>{questionText(item)}</q></> : 'has a question for you' }
    case 'orphan':
      return { who, what: 'kept running after its session ended, and nothing uses it' }
    case 'failure':
      return { who, what: failureWords(item.title, who, step) }
    default:
      if (commitsOf(item)) return { who, what: 'Ready to deploy' }
      return { who, what: item.title ? afterName(item.title, who) : (item.description ?? 'needs you') }
  }
}

type Phase = 'rest' | 'busy' | 'done' | 'leaving'

/** An approval, a notice that opens nothing else, and the names of several questions are read whole here. */
const readWhole = (item: AttentionItem) => item.kind === 'approval' || !item.activity_id || severalOf(item) != null

/** The work's kind as a square: amber when it waits for the person, red when it is stuck, blue when its agent went on. */
function Tile({ item, activity, done, on = false }: { item: AttentionItem; activity: ActivitySummary | null; done: boolean; on?: boolean }) {
  const about = activity ? null : item.subject?.type
  const channel = CHANNEL_ICON[(item.subject?.value ?? '').toLowerCase() as keyof typeof CHANNEL_ICON] ?? MessageSquare
  const Icon = about === 'machine' ? Laptop : about === 'channel' ? channel : KIND_ICON[activity ? rowKindOf(activity, null) : item.activity_kind?.startsWith('workflow') ? 'workflow' : 'agent']
  const stuck = item.kind === 'failure' || item.kind === 'orphan'
  return (
    <span className={`cp-wk-tile ${on ? 'is-working' : done ? 'is-done' : stuck ? 'is-fail' : 'is-warn'}`} aria-hidden="true">
      {done && !on ? <Check size={16} /> : <Icon size={16} />}
    </span>
  )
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
            <Button acts key={o} size="sm" variant="secondary" disabled={busy} onClick={() => onSend(o)}>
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
        <Button acts type="submit" size="sm" variant="secondary" disabled={busy || !text.trim()}>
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
          headline={answerHeadline(refused)}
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
 * then the list refreshes and the row is gone. The machine closes the item
 * before it answers, so `onActing` asks the panel to keep the row until then.
 */
export function NeedsYouRow({
  entry,
  handlers,
  narrow,
  now,
  step,
  onActing,
  aside,
}: {
  entry: QueueEntry
  handlers: NeedsHandlers
  narrow: boolean
  now: number
  step: string | null
  onActing: (state: 'started' | 'refused' | 'said') => void
  /** What follows the answers. */
  aside?: ReactNode
}) {
  const { item, activity } = entry
  const reduced = useReducedMotion()
  const { agrees, dialog } = useSwap(handlers.host)
  const [phase, setPhase] = useState<Phase>('rest')
  const [picked, setPicked] = useState<AttentionAction | null>(null)
  const [expanded, setExpanded] = useState<AttentionAction | null>(null)
  const [listed, setListed] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const [refused, setRefused] = useState<string | null>(null)
  const after = useLeaving()
  const asked = questionsOf(severalOf(item))
  const [given, give] = useGiven(item.id, asked)
  const answered = asked?.filter((q, i) => said(q, given[i])).length ?? 0
  const row = useRef<HTMLDivElement>(null)
  const words = rowWords(item, activity, step)
  const project = handlers.projectName(item.project_id)
  const fix = handlers.fixOf?.(item) ?? null
  const note = fix?.on_message ? null : fix ? fixNote(item.description) : rowNote(item, handlers.channels)
  const more = answersOf(item).find((a) => a === SEE_ALL || a.id === 'see_list')
  const finish = (action: AttentionAction | null) => {
    setPicked(action)
    setPhase('done')
    after(1500, () => {
      setPhase('leaving')
      after(reduced ? 0 : 220, () => {
        onActing('said')
        handlers.onChanged()
      })
    })
  }
  const act = async (action: AttentionAction, input?: unknown) => {
    setProblem(null)
    setRefused(null)
    if (action.id === 'open_chat') {
      if (item.activity_id) handlers.onOpenChat({ id: item.activity_id })
      return
    }
    if (action.id === 'see_list') return setListed((open) => !open)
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
    const preview = input == null ? previewOf(item, action) : null
    if (preview) {
      handlers.onPreview({ ...preview, title: words.who } as PreviewRequest)
      return
    }
    if (action.input && input == null) {
      setExpanded((open) => (open && asked ? null : action))
      return
    }
    setPhase('busy')
    onActing('started')
    try {
      if (action.id === 'accept' && askingOf(item) && !(await agrees(item.id))) {
        setPhase('rest')
        return onActing('refused')
      }
      const answer = await respond(handlers.host.iii, item.id, action.id, input)
      if (answer.status === 'completed') {
        setExpanded(null)
        if (forget(item.id)) row.current?.focus()
        if (action.id === 'keep') {
          onActing('said')
          handlers.onChanged()
        } else finish(action)
      } else {
        setPhase('rest')
        onActing('refused')
        if (expanded) setRefused(whyNotTaken(item, answer, 'The session had already moved on.'))
        else setProblem(whyNotTaken(item, answer, 'It was not applied. Nothing changed.'))
      }
    } catch (cause) {
      setPhase('rest')
      onActing('refused')
      if (expanded) setRefused(whyNotSent(item, cause))
      else setProblem(whyNotSent(item, cause))
    }
  }

  const done = phase === 'done' || phase === 'leaving'
  const doneText = asked ? { text: LEFT_WHAT, chip: allLeft(given) ? LEFT : 'Answered' } : doneWords(item, picked?.id ?? null)
  const busy = phase === 'busy'
  const doneBadge = <Badge variant="ok" className={asked ? 'cp-qs-sent' : undefined}>{doneText.chip}</Badge>
  const press = (b: RowButton) => void act(b.action, b.input)
  const open = () => item.activity_id && handlers.onInspect(item.activity_id)
  const inWords = asked && (expanded ? <>asks <span className="cp-ap-w">{countWords(asked)}</span></> : answered > 0 && `${answered} of ${asked.length} answered, not sent`)
  const what = done ? doneText.text : inWords || words.what
  const age = <Age at={item.created_at} />
  // One button: it opens the questions and puts them away, so the focus stays on it.
  const toggle = (size: 'sm' | 'lg', className: string) => (
    <Button size={size} className={expanded ? `${className} is-shut` : className} variant={expanded ? 'ghost' : 'secondary'} aria-expanded={expanded != null} aria-label={expanded ? 'Collapse' : undefined} disabled={busy} onClick={() => void act(severalOf(item) as AttentionAction)}>
      {expanded ? <ChevronUp size={16} /> : 'Answer'}
    </Button>
  )
  const wide = (
    <div className="cp-wk-need-l1">
      <Tile item={item} activity={activity} done={done} on={done && asked != null} />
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
          : asked
            ? toggle('sm', 'cp-wk-need-b')
            : rowButtons(item).map((b, i) => (
              <Button acts={!opens(b)} key={b.key} aria-expanded={b.action.id === 'see_list' ? listed : undefined} size="sm" className="cp-wk-need-b" variant={i === 0 || b.input != null ? 'secondary' : 'ghost'} disabled={busy} title={b.input} onClick={() => press(b)}>
                {busy && i === 0 ? <LoaderCircle size={16} className="iii-ui-spin" /> : null}
                <span className="cp-ui-trunc">{listed && b.action.id === 'see_list' ? 'Show less' : b.label}</span>
              </Button>
            ))}
      </span>
      {aside}
    </div>
  )
  const phoneActions = phoneButtons(item).map((b) =>
    b.action.id === 'deny' || b.action.id === 'approve' ? (
      <Button acts key={b.key} aria-label={b.label} size="lg" className="cp-wk-sq" variant={b.action.id === 'approve' ? 'primary' : 'secondary'} disabled={busy} onClick={() => press(b)}>
        {b.action.id === 'approve' ? <Check size={16} /> : <X size={16} />}
      </Button>
    ) : (
      <Button acts={!opens(b)} key={b.key} size="lg" className="cp-wk-t44" variant="secondary" disabled={busy} onClick={() => press(b)}>
        {b.label}
      </Button>
    ),
  )
  // Both answers of what a channel asks are given here and nowhere else in the row: they go under its words.
  const under = narrow && !done && isAboutChannel(item)
  const phone = (
    <div className="cp-wk-need-ph">
      <Tile item={item} activity={activity} done={done} on={done && asked != null} />
      <button type="button" className="cp-wk-need-x" onClick={open} disabled={!item.activity_id}>
        <span className={`cp-wk-need-x1 ${project ? 'is-in' : ''}`}>
          <b>{words.who}</b> {project && <span className="cp-wk-need-p">{project}</span>} <span>{age}</span>
        </span>
        <span className="cp-wk-need-x2 cp-wk-what">{what}</span>
      </button>
      {!under && <span className="cp-wk-need-a">{done ? doneBadge : asked ? toggle('lg', 'cp-wk-t44') : phoneActions}</span>}
    </div>
  )
  // Its one button is in sight; what else can be done with it is in the menu, beside it.
  const buttons = fix?.on_message || !item.actions.length ? [] : rowButtons(item)
  const first = buttons.find((b) => b.action.id !== 'dismiss')
  const rest = buttons.filter((b) => b.key !== first?.key)
  const fixRow = fix && (
    <FixRow
      fix={fix}
      project={project}
      machine={handlers.machineName}
      onOpen={item.activity_id ? open : null}
      deploy={
        first && (
          <Button acts={!opens(first)} size="sm" className="cp-fx-go" variant="primary" disabled={busy} title={first.action.id === 'deploy' ? deployHint(fix) : undefined} onClick={() => press(first)}>
            {busy && <LoaderCircle size={16} className="iii-ui-spin" />}
            {first.label}
          </Button>
        )
      }
      aside={
        <>
          {rest.length > 0 && (
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <IconButton label={`More actions for ${fixTitle(fix)}`} size={narrow ? 'touch' : 'sm'} variant="ghost" className="cp-fx-menu" disabled={busy}>
                  <Ellipsis size={16} />
                </IconButton>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                {rest.map((b) => (
                  <DropdownMenuItem acts={!opens(b)} key={b.key} onSelect={() => press(b)}>
                    {b.label}
                  </DropdownMenuItem>
                ))}
              </DropdownMenuContent>
            </DropdownMenu>
          )}
          {aside}
        </>
      }
    />
  )
  return (
    <div
      ref={row}
      role="listitem"
      data-row=""
      data-key={`need:${item.id}`}
      tabIndex={-1}
      className={`cp-wk-need ${readWhole(item) ? 'is-ask' : ''} ${asked ? 'is-set' : item.kind === 'question' ? 'is-one' : ''} ${narrow ? 'is-narrow' : ''} ${expanded || listed ? 'is-open' : ''} ${phase === 'leaving' ? (reduced ? 'is-gone' : 'is-leaving') : ''}`}
    >
      <div className="cp-wk-need-in">
        {(!done && fixRow) || (narrow ? phone : wide)}
        {narrow && !done && more && (
          <Button size="lg" variant="ghost" className="cp-wk-all" aria-expanded={more.id === 'see_list' ? listed : undefined} onClick={() => void act(more)}>
            {listed ? 'Show less' : more.label}
          </Button>
        )}
        {!done && <SendsView item={item} whole={listed} />}
        {listed && !done && !item.asked?.sends && <CommandList host={handlers.host} item={item} projectName={handlers.projectName} />}
        {problem && <p className="cp-wk-note is-alert">{problem}</p>}
        {note && !done && (!problem || isAboutChannel(item)) && <p className="cp-wk-note">{note}</p>}
        {under && <div className="cp-wk-under">{phoneActions}</div>}
        {dialog}
        {asked && expanded && !done && <QuestionSet asked={asked} given={given} busy={busy} refused={refused} onGive={give} onSend={(input) => void act(expanded, input)} />}
        {!asked && expanded && !done && (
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
function ClosedRow({ item, activity, words, narrow, leaving, reduced }: { item: AttentionItem; activity: ActivitySummary | null; words: { text: string; chip: string }; narrow: boolean; leaving: boolean; reduced: boolean }) {
  const who = nameOfWork(item, activity)
  return (
    <div role="listitem" className={`cp-wk-need ${narrow ? 'is-narrow' : ''} ${leaving ? (reduced ? 'is-gone' : 'is-leaving') : ''}`}>
      <div className="cp-wk-need-in">
        <div className="cp-wk-need-l1">
          <Tile item={item} activity={null} done />
          <span className="cp-wk-need-t">
            <b>{who}</b> <span className="cp-wk-what">{words.text}</span>
          </span>
          <span className="cp-wk-need-a">
            <Badge variant="ok">{words.chip}</Badge>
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
 * One they did act on stays until it has said what happened. Under a hand no row
 * comes or leaves: the number says there is more.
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
  above = 0,
  asked = '',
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
  /** How many of `total` Just started asks right over this panel. */
  above?: number
  /** The filters in force: another choice is answered at once, under a hand too. */
  asked?: string
}) {
  const reduced = useReducedMotion()
  const visible = items.filter((i) => asks(i) && !isMessageItem(i))
  const queue = queueEntries(visible, known, visible.length).shown
  // `total` is the machine's, and these are not in it.
  const rows = needRows(messages, queue, total - above + visible.filter(isChanging).length)
  const hand = useContext(Hand).on
  const after = useLeaving()
  const people = useInPlace(rows.people, { id: (p) => `${p.channel}:${p.who}`, left: () => null, asked })
  const [closed, setClosed] = useState<{ item: AttentionItem; words: { text: string; chip: string }; leaving: boolean; at: number }[]>([])
  const [held, setHeld] = useState<{ entry: QueueEntry; at: number }[]>([])
  const mine = useRef(new Acting())
  const seen = useRef<Map<string, { item: AttentionItem; at: number }>>(new Map())
  // What closed keeps its row until it is known what to say of it; then the closed one takes its place.
  const shown = useInPlace(rows.entries, { id: (e) => e.item.id, left: (e) => queue.find((q) => q.item.id === e.item.id) ?? (closed.some((c) => c.item.id === e.item.id) ? null : e), asked })
  const more = rows.more + rows.entries.length - shown.filter((e) => queue.some((q) => q.item.id === e.item.id)).length
  const tellClosed = (gone: { item: AttentionItem; at: number }[]) => {
    if (gone.length === 0) return
    const ids = gone.map((g) => g.item.id)
    return fetchRecords(handlers.host.iii, ids)
      .catch(() => [] as AttentionItem[])
      .then((records) => {
        for (const { item, at } of gone) {
          // Its row goes on, as the one of a fix with its agent on a message.
          if (handlers.fixOf?.(item)?.on_message) continue
          const record = records.find((r) => r.id === item.id)
          // Nobody answered: it goes without a word, but not from under a hand.
          const words = closedWords(item, record) ?? (hand && record && record.state !== 'open' ? { text: 'no longer waits for you', chip: 'Closed' } : null)
          if (!words) continue
          const row = { item, at, words, leaving: false }
          setClosed((c) => [...c, row])
          after(1500, () => {
            setClosed((c) => c.map((x) => (x.item.id === item.id ? { ...x, leaving: true } : x)))
            after(reduced ? 0 : 220, () => setClosed((c) => c.filter((x) => x.item.id !== item.id)))
          })
        }
        return records
      })
  }
  useEffect(() => {
    const open = new Set(visible.map((v) => v.id))
    const now = new Map(shown.flatMap((e, at) => (open.has(e.item.id) ? [[e.item.id, { item: e.item, at }] as const] : [])))
    const gone = [...seen.current.values()].filter((s) => !open.has(s.item.id))
    seen.current = now
    void tellClosed(gone.filter((g) => !mine.current.gone(g.item.id) && !isChanging(g.item)))
    setHeld((h) => h.filter((x) => mine.current.has(x.entry.item.id) || !now.has(x.entry.item.id)))
    // The shown list is what changes; `visible` follows it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [items, hand])
  const acting = (entry: QueueEntry, state: 'started' | 'refused' | 'said') => {
    const id = entry.item.id
    if (state === 'started') {
      const at = seen.current.get(id)?.at ?? shown.length
      mine.current.started(id, at)
      setHeld((h) => [...h, { entry, at }])
      return
    }
    const release = () => setHeld((h) => h.filter((x) => x.entry.item.id !== id))
    if (state === 'said') {
      mine.current.said(id)
      release()
      return
    }
    const at = mine.current.refused(id)
    if (at == null) return release()
    // The list dropped it meanwhile. A refused deploy opens it again: the row waits there, with the reason, until the list has it back.
    void tellClosed([{ item: entry.item, at }])?.then((records) => {
      if (records.find((r) => r.id === id)?.state === 'open') handlers.onChanged()
      else release()
    })
  }
  const kept = held.filter((h) => !shown.some((e) => e.item.id === h.entry.item.id))
  if (shown.length === 0 && closed.length === 0 && kept.length === 0 && people.length === 0) return null
  const open = (entry: QueueEntry) => (
    <NeedsYouRow key={entry.item.id} entry={entry} handlers={handlers} narrow={narrow} now={now} step={entry.item.kind === 'failure' ? failedStep(entry.activity, known) : null} onActing={(state) => acting(entry, state)} />
  )
  return (
    <section className="cp-wk-needs is-waiting" aria-label="Needs you">
      <div className="cp-wk-needs-h">
        <span>Needs you</span>
        {total > 0 && <span className="cp-wk-needs-n">{total}</span>}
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
        {placeClosed(shown, [...closed, ...kept]).map((e) => {
          if (e.type === 'open') return open(e.value)
          const row = e.value
          if ('entry' in row) return open(row.entry)
          return <ClosedRow key={`closed:${row.item.id}`} item={row.item} activity={known.find((a) => a.id === row.item.activity_id) ?? null} words={row.words} narrow={narrow} leaving={row.leaving} reduced={reduced} />
        })}
      </div>
    </section>
  )
}
