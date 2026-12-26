/**
 * What control-plane adds to the console's own Chat (empresa §3, G1.19, D64).
 *
 * `registerChat(host)` returns one disposer. Every registration is feature-detected.
 * - Cards come from `host.functionCalls.register`. The chat agent acts directly (no confirmation), so a card says
 *   what it did, with an Open link: commands::execute → "Stopped X" · attention::respond → "Approved" ·
 *   work::start → "Started work" · federation::set → "Sharing changed". The reads are cards too:
 *     summary::get → Briefing · attention::list → Needs you (buttons call attention::respond).
 * - `registerMessageBlockRenderer` only for the `iii-context` block ("About Project A").
 * - `registerComposerControl` is the context chip, `registerContextSection` the "Activity" section,
 *   `registerSessionChip` the chip in the conversation header. All three show only for a conversation the
 *   Activity opened (`chat::get` answers a scope).
 * "Edit in New work" and "Open in Activity" open the control-plane page with `context.new_work`
 * (type `NewWorkContext`) or `context.view`; the page reads them.
 */

import {
  Badge,
  Button,
  Chip,
  type ComposerControlProps,
  type ContextSectionProps,
  DropdownMenu,
  DropdownMenuTrigger,
  type FunctionCallMessage,
  type FunctionCallRenderer,
  type Host,
  type MessageBlockProps,
  type SessionChipProps,
  StatusPanel,
} from '@iii-dev/console-ui'
import { errorMessage, unwrapEnvelope } from '@iii-dev/console-ui/format'
import { CircleHelp, CircleX, Gauge, Hand, LoaderCircle, Lock, MessageSquare, Shield, Unplug } from '@iii-workers/icons'
import { useEffect, useMemo, useRef, useState } from 'react'
import { executePreview, isStale, respond } from './api'
import { chatScope, whyNot, whyNotSent, whyNotTaken } from './api-company'
import { answersOf, askedBy, askOf } from './approval'
import { AskWords, CommandList, SendsView } from './approval-view'
import { ContextChip, ContextMenu, openChatOfActivity } from './askbar'
import { briefingOf, aboutLabel, activitySectionCopy, askingOf, CHAT_SECTION_COPY, cardCaption, cardKindOf, type CardKind, contextBlock, contextSubject, isTerminalWait, rowNote, terminalAgentWord, terminalWaitText } from './company'
import { effectiveContext, useChatState } from './chat-context'
import { BriefingCard } from './briefing'
import { endsOf, lineTitle, pastWords, someOf, stopsWork } from './confirm'
import { HELD, HeldProvider, useDown } from './held'
import { actionWord, activityWord, attentionKindWord, failedResults, isTogether, leftOf, nothingToDoText, outcomeOf, previewView, sentence, sortQueue } from './model'
import { allLeft, countWords, forget, LEFT, questionsOf, severalOf, useGiven } from './questions'
import { QuestionSet } from './questions-view'
import { useSwap } from './swap'
import type { AttentionAction, AttentionItem, ChatScope, Command, Preview, ProjectRow, SummaryResponse } from './types'

export const PAGE_ID = 'control-plane'

/** What "Edit in New work" hands the page. */
export interface NewWorkContext {
  mode: 'new' | 'assign'
  project_id?: string | null
  ticket_id?: string | null
  agent?: string | null
  instruction?: string
}

const HANDLED = new Set([
  'control-plane::summary::get',
  'control-plane::attention::list',
  'control-plane::commands::execute',
  'control-plane::attention::respond',
  'control-plane::work::start',
  'control-plane::federation::set',
])

// --- project names ---------------------------------------------------------------------------

let namesCache: { at: number; promise: Promise<ProjectRow[]> } | null = null

function loadProjects(host: Host): Promise<ProjectRow[]> {
  if (namesCache && Date.now() - namesCache.at < 10_000) return namesCache.promise
  const promise = host.iii
    .call<{ projects: ProjectRow[] }>('control-plane::projects::list', {})
    .then((r) => r.projects ?? [])
    .catch(() => [] as ProjectRow[])
  namesCache = { at: Date.now(), promise }
  return promise
}

function useProjects(host: Host): ProjectRow[] {
  const [rows, setRows] = useState<ProjectRow[]>([])
  useEffect(() => {
    let stale = false
    void loadProjects(host).then((r) => !stale && setRows(r))
    return () => {
      stale = true
    }
  }, [host])
  return rows
}

function useScope(host: Host, sessionId: string): ChatScope | null | undefined {
  const [scope, setScope] = useState<ChatScope | null | undefined>(undefined)
  useEffect(() => {
    let stale = false
    void chatScope(host.iii, sessionId).then((s) => !stale && setScope(s))
    return () => {
      stale = true
    }
  }, [host, sessionId])
  return scope
}

function openPage(host: Host, context: Record<string, unknown>) {
  host.panels?.open({ pageId: PAGE_ID, context: context as never })
}

// --- cards ---------------------------------------------------------------------------------------

function parse<T>(value: unknown): T | null {
  let v = unwrapEnvelope(value)
  if (typeof v === 'string') {
    try {
      v = JSON.parse(v)
    } catch {
      return null
    }
  }
  return v && typeof v === 'object' ? (v as T) : null
}

function Card({ caption, title, chips, children, actions, note }: { caption: string; title: string; chips?: React.ReactNode; children?: React.ReactNode; actions?: React.ReactNode; note?: React.ReactNode }) {
  return (
    <div className="cp-co-cc">
      <span className="cp-co-cap cp-ui-mono">{caption}</span>
      <div className="cp-co-cc-card">
        <div className="cp-co-cc-h">
          <b>{title}</b>
          {chips}
        </div>
        {children && <div className="cp-co-cc-b">{children}</div>}
        {(actions || note) && (
          <div className="cp-co-cc-f">
            {note && <span className="cp-ui-faint">{note}</span>}
            <span className="cp-ui-hrow cp-ui-sp">{actions}</span>
          </div>
        )}
      </div>
    </div>
  )
}

function BriefingCardView({ host, message }: { host: Host; message: FunctionCallMessage }) {
  const rows = useProjects(host)
  const summary = parse<SummaryResponse>(message.output)
  if (!summary || !Array.isArray(summary.projects)) return null
  const projects = briefingOf(summary, rows)
  const shown = projects.slice(0, 2)
  const rest = projects.length - shown.length
  return (
    <Card
      caption={cardCaption(message.functionId, message.input)}
      title="Briefing · this machine"
      note={rest > 0 ? `${rest} more ${rest === 1 ? 'project' : 'projects'}` : undefined}
      actions={
        <Button size="sm" variant="secondary" onClick={() => openPage(host, { view: 'work' })}>
          Open in Activity
        </Button>
      }
    >
      <div className="cp-co-grid is-chat">
        {shown.map((p) => (
          <BriefingCard key={p.id} project={p} selected={false} dim={false} asStatic />
        ))}
        {shown.length === 0 && <span className="cp-ui-faint">No projects yet.</span>}
      </div>
    </Card>
  )
}

const KIND_ICON = { approval: Shield, question: CircleHelp, failure: CircleX, resource_warning: Gauge, orphan: Unplug, action_required: Hand } as const

function NeedsRow({ host, item, projectName, onDone }: { host: Host; item: AttentionItem; projectName: (id: string | null) => string | null; onDone: () => void }) {
  const [phase, setPhase] = useState<'rest' | 'busy' | 'done' | 'refused'>('rest')
  const [problem, setProblem] = useState<string | null>(null)
  const [listed, setListed] = useState(false)
  /** What a stop, a pause or a restart would do: the machine answers its preview, and it runs only from there. */
  const [asked, setAsked] = useState<Preview | null>(null)
  const several = severalOf(item)
  const asks = questionsOf(several)
  const [given, give] = useGiven(item.id, asks)
  const [answering, setAnswering] = useState(false)
  const [left, setLeft] = useState(false)
  const down = useDown(host)
  const { agrees, dialog } = useSwap(host)
  const Icon = KIND_ICON[item.kind as keyof typeof KIND_ICON] ?? Hand
  const asking = askingOf(item)
  const who = asking?.who ?? askedBy(item, activityWord(item, null) ?? 'Something')
  const ask = askOf(item)
  const terminal = isTerminalWait(item)
  const text = terminal ? terminalWaitText(terminalAgentWord({ label: who, name: item.activity_label ?? who })) : ((asks && (answering && phase !== 'done' ? countWords(asks) : item.description)) || (item.title ?? attentionKindWord(item.kind)))
  const actions = answersOf(item).filter((a) => !['inspect', 'review_resources', 'open_session'].includes(a.id))

  const run = async (action: AttentionAction, input?: unknown) => {
    if (action === several && input == null) return setAnswering((open) => !open)
    if (action.id === 'see_list') return setListed((open) => !open)
    if (action.id === 'open_chat') {
      if (!item.activity_id || !(await openChatOfActivity(host, item.activity_id))) openPage(host, { view: 'attention' })
      return
    }
    if (action.open) {
      openPage(host, { ...(action.open.context ?? {}) })
      host.panels?.open({ pageId: action.open.page_id, context: (action.open.context ?? {}) as never })
      return
    }
    setPhase('busy')
    setProblem(null)
    try {
      if (action.id === 'accept' && asking && !(await agrees(item.id))) return setPhase('rest')
      const out = await respond(host.iii, item.id, action.id, input)
      if (out.status === 'completed') {
        forget(item.id)
        setLeft(action === several && allLeft(given))
        setPhase('done')
        onDone()
      } else if (out.preview) {
        setPhase('rest')
        if (out.preview.will_apply.length > 0) setAsked(out.preview)
        else setProblem(nothingToDoText(action.id, previewView(out.preview)).headline)
      } else {
        setPhase('refused')
        setProblem(whyNotTaken(item, out, 'The item had already moved on. Nothing was changed.'))
      }
    } catch (cause) {
      setPhase('refused')
      setProblem(whyNotSent(item, cause))
    }
  }

  const confirm = async (preview: Preview) => {
    setPhase('busy')
    setProblem(null)
    try {
      const answer = await executePreview(host.iii, preview.preview_id, `${preview.preview_id}:chat`)
      if (isStale(answer)) {
        setPhase('rest')
        setAsked(answer.preview)
        setProblem('It changed since you asked. Check it again.')
        return
      }
      setAsked(null)
      const outcome = outcomeOf(answer)
      if (outcome === 'completed') {
        setPhase('done')
        onDone()
        return
      }
      setPhase('refused')
      setProblem(outcome === 'awaiting_approval' ? 'It waits for your approval, in Attention.' : outcome === 'working' ? 'Still working. The result appears in History.' : failedWords(answer, preview.action))
    } catch (cause) {
      setAsked(null)
      setPhase('refused')
      setProblem(whyNot(cause))
    }
  }

  if (asked) {
    const n = endsOf(asked).length
    const stay = [...asked.kept_shared, ...leftOf(asked)].map((i) => i.name || i.label || 'something')
    return (
      <div className="cp-co-nrow" role="group" aria-label={lineTitle(asked.action, who)}>
        <span className={`cp-co-ntile is-${item.severity}`} aria-hidden="true">
          <Icon size={16} />
        </span>
        <span className="cp-co-ntext">
          <b className="cp-ui-trunc">{lineTitle(asked.action, who)}</b>
          <span className="cp-ui-faint cp-ui-trunc">{n > 1 || stay.length > 0 ? `${n} will ${asked.action}${stay.length > 0 ? ` · ${someOf(stay)} won't` : ''}` : text}</span>
        </span>
        <span className="cp-co-nact">
          <Button size="sm" variant="ghost" disabled={phase === 'busy'} onClick={() => setAsked(null)}>
            Cancel
          </Button>
          <Button size="sm" variant={stopsWork(asked.action) ? 'destructive' : 'primary'} title={down ? HELD : undefined} disabled={down || phase === 'busy'} onClick={() => void confirm(asked)}>
            {phase === 'busy' && <LoaderCircle size={16} className="iii-ui-spin" />}
            {actionWord(asked.action)}
          </Button>
        </span>
        {problem && <span className="cp-co-nprob">{problem}</span>}
      </div>
    )
  }
  return (
    <div className={`cp-co-nrow ${phase === 'done' ? 'is-done' : ''}`}>
      <span className={`cp-co-ntile is-${item.severity}`} aria-hidden="true">
        <Icon size={16} />
      </span>
      <span className="cp-co-ntext">
        <b className="cp-ui-trunc">{who}</b>
        {ask ? (
          <span className="cp-ui-faint cp-ap">
            <AskWords ask={ask} />
          </span>
        ) : asking ? (
          <span className="cp-ui-faint cp-ap">{`${asking.what} ${rowNote(item)}`}</span>
        ) : (
          <span className="cp-ui-faint cp-ui-trunc">{text}</span>
        )}
      </span>
      <span className="cp-co-nact">
        {phase === 'done' ? (
          <Chip tone="success">{left ? LEFT : 'Done'}</Chip>
        ) : (
          actions.map((a) =>
            a.input?.type === 'choice' && a.input.options ? (
              a.input.options.map((o) => (
                <Button key={`${a.id}-${o}`} size="sm" variant="secondary" title={down ? HELD : undefined} disabled={down || phase === 'busy'} onClick={() => void run(a, o)}>
                  {o}
                </Button>
              ))
            ) : a.input?.type === 'text' ? null : (
              <Button key={a.id} aria-expanded={a.id === 'see_list' ? listed : a === several ? answering : undefined} size="sm" variant={a.id === 'deny' || a.style === 'ghost' ? 'ghost' : 'secondary'} title={down ? HELD : undefined} disabled={down || phase === 'busy'} onClick={() => void run(a)}>
                {phase === 'busy' ? <LoaderCircle size={16} className="iii-ui-spin" /> : null}
                {listed && a.id === 'see_list' ? 'Show less' : answering && a === several ? 'Collapse' : a.label}
              </Button>
            ),
          )
        )}
      </span>
      {phase !== 'done' && <SendsView item={item} whole={listed} />}
      {listed && phase !== 'done' && !item.asked?.sends && <CommandList host={host} item={item} projectName={projectName} />}
      {dialog}
      {asks && answering && phase !== 'done' ? (
        <HeldProvider held={down}>
          <QuestionSet asked={asks} given={given} busy={phase === 'busy'} refused={problem} onGive={give} onSend={(input) => void run(several as AttentionAction, input)} />
        </HeldProvider>
      ) : (
        problem && <span className="cp-co-nprob">{problem}</span>
      )}
    </div>
  )
}

function NeedsCardView({ host, message }: { host: Host; message: FunctionCallMessage }) {
  const rows = useProjects(host)
  const out = parse<{ items: AttentionItem[] }>(message.output)
  const [gone, setGone] = useState<ReadonlySet<string>>(new Set())
  if (!out || !Array.isArray(out.items)) return null
  const projectId = (message.input as { project_id?: string } | null)?.project_id
  const name = projectId ? rows.find((p) => p.id === projectId)?.name : null
  const items = sortQueue(out.items).filter((i) => !isTogether(i) && !gone.has(i.id))
  return (
    <Card caption={cardCaption(message.functionId, message.input)} title={name ? `Needs you in ${name}` : 'Needs you'} chips={items.length > 0 ? <Badge variant="warn">{items.length}</Badge> : null} note="Answering here is the same as in Activity.">
      <div className="cp-co-nlist">
        {items.length === 0 && <span className="cp-ui-faint">Nothing needs you.</span>}
        {items.map((item) => (
          <NeedsRow key={item.id} host={host} item={item} projectName={(id) => rows.find((p) => p.id === id)?.name ?? null} onDone={() => setTimeout(() => setGone((s) => new Set(s).add(item.id)), 1500)} />
        ))}
      </div>
    </Card>
  )
}

// --- results: the chat acts directly, and says what it did -----------------------------------------

const DETAIL_PAGE_ID = 'control-plane-activity'

const PAST: Record<string, string> = { stop: 'Stopped', pause: 'Paused', restart: 'Restarted', resume: 'Resumed', close: 'Closed', message: 'Sent a message to', start: 'Started', delegate: 'Assigned' }
const RESPONSE: Record<string, string> = { approve: 'Approved', deny: 'Denied', answer: 'Answered', dismiss: 'Dismissed', block: 'Blocked', allow: 'Allowed', deploy: 'Going live now' }

function useActivityName(host: Host, id: string | undefined): string | null {
  const [name, setName] = useState<string | null>(null)
  useEffect(() => {
    if (!id) return
    let stale = false
    host.iii
      .call<{ activity: { name?: string; label?: string | null } }>('control-plane::activities::get', { activity_id: id })
      .then((r) => !stale && setName(r.activity.label || r.activity.name || null))
      .catch(() => undefined)
    return () => {
      stale = true
    }
  }, [host, id])
  return name
}

function openActivityPane(host: Host, id: string) {
  host.panels?.open({ pageId: DETAIL_PAGE_ID, context: { activity_id: id } as never })
}

function OpenButton({ onClick }: { onClick: () => void }) {
  return (
    <Button size="sm" variant="secondary" onClick={onClick}>
      Open
    </Button>
  )
}

/** "shop-api: its worker isn't connected." for each thing a command left as it was. */
const failedWords = (command: Command, action?: string): string =>
  failedResults(command, action)
    .map((r) => (r.name ? `${r.name}: ${r.reason}.` : sentence(r.reason)))
    .join(' ') || 'It did not answer. Nothing changed.'

function ExecuteResult({ host, message }: { host: Host; message: FunctionCallMessage }) {
  const command = parse<Command>(message.output)
  const results = command?.results ?? []
  const done = results.filter((r) => r.status === 'completed')
  const first = (done[0] ?? results[0])?.activity_id
  const name = useActivityName(host, first)
  if (!command) return null
  const word = PAST[command.action ?? ''] ?? 'Done'
  const outcome = outcomeOf(command)
  const caption = cardCaption(message.functionId, message.input)
  if (outcome === 'awaiting_approval') {
    return (
      <Card caption={caption} title="Waiting for your approval" actions={<OpenButton onClick={() => openPage(host, { view: 'attention' })} />}>
        <p className="cp-ui-desc">A policy asks for approval first. It is in Attention.</p>
      </Card>
    )
  }
  // The agent says the list, and asks (D-189). A call that was refused ran nothing either: the agent reads why, and
  // the next card says what it did.
  if (command.status === 'SHOW_FIRST' || command.error?.message) return <Card caption={caption} title="Nothing ran yet" />
  if (outcome === 'failed' || done.length === 0) {
    return (
      <Card caption={caption} title="Not done">
        <p className="cp-ui-desc">{failedWords(command)}</p>
      </Card>
    )
  }
  const failed = failedResults(command).length
  const what = done.length > 1 ? `${done.length} items` : (name ?? 'it')
  const title = done.some((r) => r.effect === 'deleted') ? pastWords(command.action ?? '', done, done.length > 1 ? null : what) : `${word} ${what}`
  return (
    <Card caption={caption} title={title} actions={first ? <OpenButton onClick={() => openActivityPane(host, first)} /> : null}>
      {failed > 0 && <p className="cp-ui-desc">{failedWords(command)}</p>}
    </Card>
  )
}

function RespondResult({ host, message }: { host: Host; message: FunctionCallMessage }) {
  const out = parse<{ status?: string; message?: string }>(message.output)
  const input = (message.input ?? {}) as { action_id?: string; input?: { answers?: unknown[] } }
  if (!out) return null
  const answers = input.input?.answers
  const left = answers?.length && answers.every((a) => a === null)
  const caption = cardCaption(message.functionId, message.input)
  if (out.status && out.status !== 'completed') {
    return (
      <Card caption={caption} title="Not done">
        <p className="cp-ui-desc">{out.message || 'The item had already moved on. Nothing was changed.'}</p>
      </Card>
    )
  }
  return <Card caption={caption} title={left ? LEFT : (RESPONSE[input.action_id ?? ''] ?? 'Done')} actions={<OpenButton onClick={() => openPage(host, { view: 'attention' })} />} />
}

function StartResult({ host, message }: { host: Host; message: FunctionCallMessage }) {
  const out = parse<{ activity_id?: string }>(message.output)
  if (!out) return null
  return (
    <Card caption={cardCaption(message.functionId, message.input)} title="Started work" actions={out.activity_id ? <OpenButton onClick={() => openActivityPane(host, out.activity_id as string)} /> : <OpenButton onClick={() => openPage(host, { view: 'work' })} />} />
  )
}

function SharingResult({ host, message }: { host: Host; message: FunctionCallMessage }) {
  return <Card caption={cardCaption(message.functionId, message.input)} title="Sharing changed" actions={<OpenButton onClick={() => openPage(host, { view: 'sharing' })} />} />
}

function CardView({ host, message, kind }: { host: Host; message: FunctionCallMessage; kind: CardKind }) {
  switch (kind) {
    case 'briefing':
      return <BriefingCardView host={host} message={message} />
    case 'needs_you':
      return <NeedsCardView host={host} message={message} />
    case 'executed':
      return <ExecuteResult host={host} message={message} />
    case 'responded':
      return <RespondResult host={host} message={message} />
    case 'started':
      return <StartResult host={host} message={message} />
    case 'sharing':
      return <SharingResult host={host} message={message} />
    default:
      return null
  }
}

/** The renderer that claims the functions the chat agent reads and acts with. */
export function createCardRenderer(host: Host): FunctionCallRenderer {
  const render = (message: FunctionCallMessage) => {
    const kind = cardKindOf(message.functionId, message.input)
    if (!kind || message.running || message.output === undefined) return null
    return <CardView host={host} message={message} kind={kind} />
  }
  return {
    id: 'control-plane/cards',
    isMatch: (functionId) => HANDLED.has(functionId),
    tryRender: render,
    tryRenderDisplay: render,
    metadata: { display: true },
    rowSummary: (message) => {
      const kind = cardKindOf(message.functionId, message.input)
      if (kind === 'briefing') return { title: 'Briefing · this machine', subtitle: message.functionId }
      if (kind === 'needs_you') return { title: 'Needs you', subtitle: message.functionId }
      if (kind === 'executed') return { title: 'Ran a command', subtitle: message.functionId }
      if (kind === 'responded') return { title: 'Answered Needs you', subtitle: message.functionId }
      if (kind === 'started') return { title: 'Started work', subtitle: message.functionId }
      if (kind === 'sharing') return { title: 'Changed sharing', subtitle: message.functionId }
      return null
    },
  }
}

// --- the iii-context block ----------------------------------------------------------------------------

function ContextBlockView({ host, attributes }: { host: Host; attributes: MessageBlockProps['attributes'] }) {
  const rows = useProjects(host)
  const names = useMemo(() => new Map(rows.map((p) => [p.id, p.name])), [rows])
  return (
    <span className="cp-co-about">
      <Lock size={16} aria-hidden="true" />
      {aboutLabel({ scope: attributes.scope, project: attributes.project, activity: attributes.activity }, names)}
    </span>
  )
}

// --- the composer chip, the context section and the header chip ---------------------------------------------

function ComposerChip({ host, props }: { host: Host; props: ComposerControlProps }) {
  const scope = useScope(host, props.sessionId)
  const rows = useProjects(host)
  const state = useChatState()
  // The person's explicit choice goes into the chat's field as an ids-only block (D64).
  const seen = useRef<string | null>(null)
  const chosen = state.pinned ?? (state.follow ? null : state.chosen)
  useEffect(() => {
    const block = chosen ? contextBlock(chosen) : null
    const key = block ?? ''
    if (seen.current === null) {
      seen.current = key
      return
    }
    if (key === seen.current) return
    seen.current = key
    if (block && scope) host.chat?.compose?.({ text: `${block}\n\n`, sessionId: props.sessionId })
  }, [chosen, scope, host, props.sessionId])
  if (!scope) return null
  return <ContextChip projects={rows} className="is-composer" />
}

function ActivitySection({ host, props }: { host: Host; props: ContextSectionProps }) {
  const scope = useScope(host, props.sessionId)
  const rows = useProjects(host)
  const state = useChatState()
  const context = effectiveContext(state)
  const { setSummary } = props
  useEffect(() => {
    setSummary(scope ? { brief: context.label, empty: false } : { empty: true })
  }, [scope, context.label, setSummary])
  if (!scope) return null
  const copy = activitySectionCopy(contextSubject({ scope: scope.scope, project: context.kind === 'project' ? context.label : null, activity: context.kind === 'machine' ? null : context.label }))
  return (
    <div className="cp-co-sec">
      <p className="cp-ui-desc">{copy.intro}</p>
      <p className="cp-ui-desc">{CHAT_SECTION_COPY.reads}</p>
      <div className="cp-ui-hrow">
        <ContextChip projects={rows} />
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button size="sm" variant="ghost">
              Change
            </Button>
          </DropdownMenuTrigger>
          <ContextMenu state={state} projects={rows} />
        </DropdownMenu>
      </div>
    </div>
  )
}

function HeaderChip({ host, props }: { host: Host; props: SessionChipProps }) {
  const scope = useScope(host, props.sessionId)
  const state = useChatState()
  if (!scope) return null
  const context = state.sessionId === props.sessionId ? effectiveContext(state) : { label: 'This machine' }
  return (
    <span className="cp-co-hchip" title="What this chat is about">
      <MessageSquare size={16} aria-hidden="true" />
      {context.label}
    </span>
  )
}

/** Every registration the chat gets; the disposer undoes them all. */
export function registerChat(host: Host): () => void {
  const undo: (() => void)[] = []
  undo.push(host.functionCalls.register(createCardRenderer(host)))
  const chat = host.chat
  const block = chat?.registerMessageBlockRenderer?.({ tag: 'iii-context', render: (p) => <ContextBlockView host={host} attributes={p.attributes} /> })
  if (block) undo.push(block)
  const control = chat?.registerComposerControl?.({ id: 'control-plane-context', placement: 'footer', render: (p) => <ComposerChip host={host} props={p} /> })
  if (control) undo.push(control)
  const section = chat?.registerContextSection?.({ id: 'control-plane-activity', title: 'Activity', order: 150, render: (p) => <ActivitySection host={host} props={p} /> })
  if (section) undo.push(section)
  const chip = chat?.registerSessionChip({ id: 'control-plane-context', render: (p) => <HeaderChip host={host} props={p} /> })
  if (chip) undo.push(chip)
  return () => {
    for (const fn of undo.splice(0)) fn()
  }
}
