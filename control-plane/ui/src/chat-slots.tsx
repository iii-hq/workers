/**
 * What control-plane adds to the console's own Chat (empresa §3, G1.19, D64, D65).
 *
 * `registerChat(host)` returns one disposer. Every registration is feature-detected.
 * - Cards come from `host.functionCalls.register`: the chat agent only reads and proposes, and each card runs
 *   only on the person's click, with origin `local`:
 *     summary::get → Briefing · attention::list → Needs you (buttons call attention::respond) ·
 *     commands::preview {stop|pause|restart…} → Stop preview · {start|delegate} → Start work ·
 *     {message} → "Send to Agent session?" and, after the click, "Sent".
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
import { CircleHelp, CircleX, Gauge, GitCompareArrows, Hand, LoaderCircle, Lock, MessageSquare, Shield, Unplug } from '@iii-workers/icons'
import { useEffect, useMemo, useRef, useState } from 'react'
import { executePreview, respond } from './api'
import { chatScope } from './api-company'
import { ContextMenu } from './askbar'
import { ContextChip } from './askbar'
import { briefingOf, aboutLabel, activitySectionCopy, CHAT_SECTION_COPY, cardCaption, cardKindOf, type CardKind, contextBlock, contextSubject, isTerminalWait, messageSentLine, previewButton, previewChips, previewTitle, startLine, terminalAgentWord, terminalWaitText } from './company'
import { effectiveContext, useChatState } from './chat-context'
import { BriefingCard } from './briefing'
import { activityWord, attentionKindWord, outcomeOf, sortQueue } from './model'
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

const HANDLED = new Set(['control-plane::summary::get', 'control-plane::attention::list', 'control-plane::commands::preview'])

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

const KIND_ICON = { approval: Shield, question: CircleHelp, failure: CircleX, resource_warning: Gauge, conflict: GitCompareArrows, orphan: Unplug, action_required: Hand } as const

function NeedsRow({ host, item, onDone }: { host: Host; item: AttentionItem; onDone: () => void }) {
  const [phase, setPhase] = useState<'rest' | 'busy' | 'done' | 'refused'>('rest')
  const [problem, setProblem] = useState<string | null>(null)
  const Icon = KIND_ICON[item.kind as keyof typeof KIND_ICON] ?? Hand
  const who = activityWord(item, null) ?? 'Something'
  const terminal = isTerminalWait(item)
  const text = terminal ? terminalWaitText(terminalAgentWord({ label: who, name: item.activity_label ?? who })) : (item.title ?? attentionKindWord(item.kind))
  const actions = item.actions.filter((a) => !['inspect', 'review_resources', 'open_session'].includes(a.id))

  const run = async (action: AttentionAction, input?: string) => {
    if (action.open) {
      openPage(host, { ...(action.open.context ?? {}) })
      host.panels?.open({ pageId: action.open.page_id, context: (action.open.context ?? {}) as never })
      return
    }
    setPhase('busy')
    setProblem(null)
    try {
      const out = await respond(host.iii, item.id, action.id, input)
      if (out.result === 'applied') {
        setPhase('done')
        onDone()
      } else {
        setPhase('refused')
        setProblem(out.message || 'The item had already moved on. Nothing was changed.')
      }
    } catch (cause) {
      setPhase('refused')
      setProblem(errorMessage(cause))
    }
  }

  return (
    <div className={`cp-co-nrow ${phase === 'done' ? 'is-done' : ''}`}>
      <span className={`cp-co-ntile is-${item.severity}`} aria-hidden="true">
        <Icon size={16} />
      </span>
      <span className="cp-co-ntext">
        <b className="cp-ui-trunc">{who}</b>
        <span className="cp-ui-faint cp-ui-trunc">{text}</span>
      </span>
      <span className="cp-co-nact">
        {phase === 'done' ? (
          <Chip tone="success">Done</Chip>
        ) : (
          actions.map((a) =>
            a.input?.type === 'choice' && a.input.options ? (
              a.input.options.map((o) => (
                <Button key={`${a.id}-${o}`} size="sm" variant="secondary" disabled={phase === 'busy'} onClick={() => void run(a, o)}>
                  {o}
                </Button>
              ))
            ) : a.input?.type === 'text' ? null : (
              <Button key={a.id} size="sm" variant={a.id === 'deny' || a.style === 'ghost' ? 'ghost' : 'secondary'} disabled={phase === 'busy'} onClick={() => void run(a)}>
                {phase === 'busy' ? <LoaderCircle size={16} className="iii-ui-spin" /> : null}
                {a.label}
              </Button>
            ),
          )
        )}
      </span>
      {problem && <span className="cp-co-nprob">{problem}</span>}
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
  const items = sortQueue(out.items).filter((i) => !gone.has(i.id))
  return (
    <Card caption={cardCaption(message.functionId, message.input)} title={name ? `Needs you in ${name}` : 'Needs you'} chips={items.length > 0 ? <Badge variant="warn">{items.length}</Badge> : null} note="Answering here is the same as in Activity.">
      <div className="cp-co-nlist">
        {items.length === 0 && <span className="cp-ui-faint">Nothing needs you.</span>}
        {items.map((item) => (
          <NeedsRow key={item.id} host={host} item={item} onDone={() => setTimeout(() => setGone((s) => new Set(s).add(item.id)), 1500)} />
        ))}
      </div>
    </Card>
  )
}

type Run = { phase: 'ready' } | { phase: 'running' } | { phase: 'cancelled' } | { phase: 'done'; command: Command } | { phase: 'failed'; text: string }

/** Runs `commands::execute` on the person's click. */
function useRun(host: Host, preview: Preview | null): [Run, () => void, () => void] {
  const [run, setRun] = useState<Run>({ phase: 'ready' })
  const go = () => {
    if (!preview || run.phase === 'running') return
    setRun({ phase: 'running' })
    executePreview(host.iii, preview.preview_id, `chat-${preview.preview_id}`)
      .then((out) => {
        if ('preview' in out) setRun({ phase: 'failed', text: 'Work changed since it was made. Nothing was changed. Ask the chat again.' })
        else setRun({ phase: 'done', command: out })
      })
      .catch((cause) => setRun({ phase: 'failed', text: `${errorMessage(cause)} Nothing was changed.` }))
  }
  return [run, go, () => setRun({ phase: 'cancelled' })]
}

function Outcome({ run, doneText }: { run: Run; doneText: string }) {
  if (run.phase === 'failed') return <StatusPanel variant="alert" headline="Not done" detail={run.text} />
  if (run.phase === 'cancelled') return <span className="cp-ui-faint">Cancelled. Nothing changed.</span>
  if (run.phase === 'done') {
    const o = outcomeOf(run.command)
    if (o === 'completed') return <Chip tone="success">{doneText}</Chip>
    if (o === 'awaiting_approval') return <StatusPanel variant="info" headline="Waiting for your approval" detail="A policy asks for approval first. Nothing changes until you approve it in Attention." />
    return <StatusPanel variant="warn" headline={o === 'partial' ? 'Done, partly' : 'Not done'} detail={run.command.results?.find((r) => r.reason)?.reason ?? 'Nothing else changed.'} />
  }
  return null
}

function PreviewCardView({ host, message }: { host: Host; message: FunctionCallMessage }) {
  const preview = parse<Preview>(message.output)
  const [run, go, cancel] = useRun(host, preview)
  if (!preview || !Array.isArray(preview.will_apply)) return null
  const action = preview.action
  const verb = ({ stop: 'stop', pause: 'pause', restart: 'restart', resume: 'resume', close: 'close' } as Record<string, string>)[action] ?? action
  const first = preview.will_apply[0]
  const what = first?.label || first?.name || 'work'
  const kept = preview.kept_shared
  const sentence = [
    preview.will_apply.length > 0 ? `${preview.will_apply.map((i) => i.label || i.name).join(', ')} ${verb === 'stop' ? 'stop' : `will ${verb}`}.` : null,
    kept.length > 0 ? `${kept.map((i) => i.label || i.name).join(', ')} ${kept.length === 1 ? 'is' : 'are'} kept: ${kept[0]?.used_by?.length ? `${kept[0].used_by.join(', ')} uses ${kept.length === 1 ? 'it' : 'them'}` : 'other work uses it'}.` : null,
  ]
    .filter(Boolean)
    .join(' ')
  const chips = previewChips(preview.counts, verb === 'stop' ? 'stop' : verb)
  const open = run.phase === 'ready' || run.phase === 'running'
  return (
    <Card
      caption={cardCaption(message.functionId, message.input)}
      title={previewTitle(action, what)}
      chips={chips.map((c) => (
        <Chip key={c.text} tone={c.tone === 'alert' ? 'danger' : 'neutral'}>
          {c.text}
        </Chip>
      ))}
      note={open ? `Nothing ${verb === 'stop' ? 'stops' : 'changes'} until you click.` : undefined}
      actions={
        open ? (
          <>
            <Button size="sm" variant="ghost" onClick={cancel} disabled={run.phase === 'running'}>
              Cancel
            </Button>
            <Button size="sm" variant={action === 'stop' || action === 'restart' ? 'destructive' : 'primary'} disabled={run.phase === 'running' || preview.counts.will_apply === 0} onClick={go}>
              {run.phase === 'running' ? <LoaderCircle size={16} className="iii-ui-spin" /> : null}
              {previewButton(action, preview.counts.will_apply)}
            </Button>
          </>
        ) : null
      }
    >
      <p className="cp-co-p">{sentence || 'Nothing would change.'}</p>
      {preview.requires_approval && open && <p className="cp-ui-desc">A policy asks for your approval before this goes ahead.</p>}
      <Outcome run={run} doneText={`${verb === 'stop' ? 'Stopped' : 'Done'} ${preview.counts.will_apply}`} />
    </Card>
  )
}

function StartCardView({ host, message }: { host: Host; message: FunctionCallMessage }) {
  const rows = useProjects(host)
  const preview = parse<Preview>(message.output)
  const [run, go] = useRun(host, preview)
  const input = (message.input ?? {}) as { action?: string; target?: { project_id?: string; activity_id?: string }; args?: { kind?: string; input?: { message?: string; agent?: string }; ticket_id?: string; message?: string; agent?: string } }
  if (!preview) return null
  const target = input.target ?? {}
  const args = input.args ?? {}
  const projectName = target.project_id ? rows.find((p) => p.id === target.project_id)?.name : null
  const ticketId = args.ticket_id ?? (input.action === 'delegate' ? target.activity_id : undefined)
  const instruction = args.input?.message ?? args.message ?? ''
  const agent = args.input?.agent ?? args.agent ?? null
  const open = run.phase === 'ready' || run.phase === 'running'
  return (
    <Card
      caption={cardCaption(message.functionId, message.input)}
      title="Start work?"
      actions={
        open ? (
          <>
            <Button
              size="sm"
              variant="ghost"
              onClick={() => openPage(host, { new_work: { mode: input.action === 'delegate' ? 'assign' : 'new', project_id: target.project_id ?? null, ticket_id: ticketId ?? null, agent, instruction } satisfies NewWorkContext })}
            >
              Edit in New work
            </Button>
            <Button size="sm" variant="primary" disabled={run.phase === 'running'} onClick={go}>
              {run.phase === 'running' ? <LoaderCircle size={16} className="iii-ui-spin" /> : null}
              Start
            </Button>
          </>
        ) : null
      }
    >
      <p className="cp-co-p">{startLine({ project: projectName, ticket: ticketId ? 'a ticket' : null, agent: agent ?? undefined })}</p>
      {instruction && <blockquote className="cp-co-quote">{instruction}</blockquote>}
      <Outcome run={run} doneText="Started" />
    </Card>
  )
}

function MessageCardView({ host, message }: { host: Host; message: FunctionCallMessage }) {
  const rows = useProjects(host)
  const preview = parse<Preview>(message.output)
  const [run, go, cancel] = useRun(host, preview)
  if (!preview) return null
  const input = (message.input ?? {}) as { target?: { activity_id?: string }; args?: { text?: string } }
  const text = input.args?.text ?? ''
  const id = input.target?.activity_id
  const sent = run.phase === 'done' && outcomeOf(run.command) === 'completed'
  const projectName = rows.find((p) => p.id === (preview.target as { project_id?: string })?.project_id)?.name ?? null
  const openChat = async () => {
    if (!id) return
    try {
      const got = await host.iii.call<{ activity: { external_id?: string | null } }>('control-plane::activities::get', { activity_id: id })
      const session = got.activity.external_id
      if (session) host.chat?.openConversation?.(session)
    } catch {
      /* the conversation stays in Chat's list */
    }
  }
  if (sent) {
    return (
      <Card caption={cardCaption(message.functionId, message.input)} title="Sent to Agent session" actions={<Button size="sm" variant="secondary" onClick={() => void openChat()}>Open its chat</Button>}>
        <blockquote className="cp-co-quote">{text}</blockquote>
        <p className="cp-ui-desc">{messageSentLine(projectName)}</p>
      </Card>
    )
  }
  const open = run.phase === 'ready' || run.phase === 'running'
  return (
    <Card
      caption={cardCaption(message.functionId, message.input)}
      title="Send to Agent session?"
      note={open ? 'Nothing is sent until you click.' : undefined}
      actions={
        open ? (
          <>
            <Button size="sm" variant="ghost" onClick={cancel} disabled={run.phase === 'running'}>
              Cancel
            </Button>
            <Button size="sm" variant="primary" disabled={run.phase === 'running'} onClick={go}>
              {run.phase === 'running' ? <LoaderCircle size={16} className="iii-ui-spin" /> : null}
              Send
            </Button>
          </>
        ) : null
      }
    >
      <blockquote className="cp-co-quote">{text}</blockquote>
      <Outcome run={run} doneText="Sent" />
    </Card>
  )
}

function CardView({ host, message, kind }: { host: Host; message: FunctionCallMessage; kind: CardKind }) {
  switch (kind) {
    case 'briefing':
      return <BriefingCardView host={host} message={message} />
    case 'needs_you':
      return <NeedsCardView host={host} message={message} />
    case 'preview':
      return <PreviewCardView host={host} message={message} />
    case 'start':
      return <StartCardView host={host} message={message} />
    case 'message':
      return <MessageCardView host={host} message={message} />
    default:
      return null
  }
}

/** The renderer that claims the three functions the chat agent reads and proposes with. */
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
      if (kind === 'start') return { title: 'Start work?', subtitle: message.functionId }
      if (kind === 'message') return { title: 'Send to Agent session?', subtitle: message.functionId }
      if (kind === 'preview') return { title: 'Preview', subtitle: message.functionId }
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
