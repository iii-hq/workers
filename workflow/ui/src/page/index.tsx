import {
  Badge,
  type BadgeVariant,
  Button,
  EmptyState,
  type Host,
  List,
  PageBody,
  PageHeader,
  PageMain,
  type PageRenderProps,
  PageShell,
  StatusPanel,
} from '@iii-dev/console-ui'
import { formatDateTime } from '@iii-dev/console-ui/format'
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import uiClasses from '@iii-dev/console-ui/ui-classes'
import { ChevronRight, MessageSquare, MessageSquarePlus, Workflow } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import { WorkflowSteps } from '../context-section/steps'
import { hasGaps, needsLastRead, readWorkflowDetails, WORKFLOW_REFRESH_MS } from '../context-section/use-runs'
import { isLiveRun, type WorkflowRunView } from '../lib/run-view'
import { line, readContinuation } from './continue'
import { observeTurns } from './observe'
import { type Summary, useChatNames, usePage, usePageVisible } from './use-page'

function outcome(run: Summary): [BadgeVariant, string] {
  if (run.waiting_approval) return ['warn', 'Needs approval']
  if (run.paused) return ['default', 'Paused']
  if (run.status === 'failed') return ['alert', 'Failed']
  if (run.status === 'cancelled') return ['default', 'Cancelled']
  if (run.status === 'completed') return ['ok', 'Completed']
  return ['accent', 'Running']
}

function Retry({ headline, retry }: { headline: string; retry: () => void }) {
  return (
    <StatusPanel
      variant="alert"
      role="alert"
      headline={headline}
      action={
        <Button variant="secondary" size="sm" onClick={retry}>
          Try again
        </Button>
      }
    />
  )
}

type RowProps = { host: Host; active: boolean; run: Summary; revision: number }

function Steps({ host, active, run, revision }: RowProps) {
  const [view, setView] = useState<WorkflowRunView | null>()
  const [expanded, setExpanded] = useState<Record<string, boolean>>({})
  const [failed, setFailed] = useState(false)
  const [attempt, setAttempt] = useState(0)
  const { run_id: runId, title, created_at: at } = run
  const ended = !isLiveRun(run.status)
  const loaded = useRef<{ revision: number; attempt: number } | undefined>(undefined)
  useEffect(() => {
    if (!active || ended) return
    return observeTurns(host.iii, runId, () => setAttempt((n) => n + 1))
  }, [host.iii, active, ended, runId])
  useEffect(() => {
    if (!active || (loaded.current?.revision === revision && loaded.current.attempt === attempt)) return
    let disposed = false
    let timer: number | undefined
    let filled = false
    const visible = () => !disposed && !document.hidden
    const read = async () => {
      const ref = { runId, at, title: title ?? undefined }
      try {
        const next = await readWorkflowDetails(host.iii, ref, visible)
        if (disposed) return
        setView(next)
        setFailed(false)
        // A gap is asked about once: the harness may have nothing to say.
        const again = needsLastRead(runId) || (!filled && hasGaps(runId))
        filled = true
        if (again) timer = window.setTimeout(read, WORKFLOW_REFRESH_MS)
        else loaded.current = { revision, attempt }
      } catch {
        if (disposed) return
        setFailed(true)
        timer = window.setTimeout(read, WORKFLOW_REFRESH_MS)
      }
    }
    void read()
    return () => {
      disposed = true
      window.clearTimeout(timer)
    }
  }, [host.iii, active, runId, at, title, revision, attempt])

  if (failed) return <Retry headline="Could not load steps" retry={() => setAttempt((n) => n + 1)} />
  if (view === undefined) return <p role="status">Loading steps…</p>
  if (!view) return <p role="status">This run is no longer available.</p>
  if (!view.nodeCount) return <p>No steps to show.</p>
  return (
    <div className={uiClasses.tree}>
      <WorkflowSteps
        run={view}
        active={active}
        expanded={expanded}
        onSetOpen={(key, open) => setExpanded((prior) => ({ ...prior, [key]: open }))}
        onOpenNode={host.chat?.openConversation ?? host.chat?.selectConversation}
      />
    </div>
  )
}

/** For a run that has no chat as well: one starts only if the person wants it. */
function Continue({ host, run }: { host: Host; run: Summary }) {
  const [state, setState] = useState<'reading' | 'gone' | 'failed'>()
  const chat = host.chat
  if (!chat?.openDraft || isLiveRun(run.status)) return null
  const open = async () => {
    setState('reading')
    try {
      const text = await readContinuation(host.iii, run.run_id, run.title ?? undefined)
      if (text) chat.openDraft?.({ text, title: line(run.title || `Run ${run.run_id}`) })
      setState(text ? undefined : 'gone')
    } catch {
      setState('failed')
    }
  }
  return (
    <>
      <button type="button" disabled={state === 'reading'} onClick={() => void open()}>
        <MessageSquarePlus aria-hidden />
        <span>Continue in a new chat</span>
      </button>
      {state === 'gone' && <span role="status">This run is no longer available.</span>}
      {state === 'failed' && <span role="alert">Could not read the run. Try again.</span>}
    </>
  )
}

function RunRow({ host, run, active, chatName, revision }: RowProps & { chatName?: string }) {
  const [open, setOpen] = useState(false)
  const format = useDateTimeFormat()
  const [variant, label] = outcome(run)
  const session = run.caller_session_id
  const openChat = host.chat?.openConversation ?? host.chat?.selectConversation
  return (
    <div className="wf-run">
      <button
        type="button"
        className={`${uiClasses.listItem} wf-run-toggle`}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        <ChevronRight aria-hidden className={open ? 'wf-ctx-chevron wf-ctx-open' : 'wf-ctx-chevron'} />
        <span className="wf-run-copy">
          <span className="wf-run-line">
            <strong>{run.title || `Run ${run.run_id}`}</strong>
            <Badge variant={variant}>{label}</Badge>
          </span>
          <span className="wf-run-line wf-faint">
            <span>
              {run.done} of {run.steps} {run.steps === 1 ? 'step' : 'steps'} done
            </span>
            <span>Started {formatDateTime(run.created_at, {}, format)}</span>
            {run.kept_until && <span>Kept until {formatDateTime(run.kept_until, {}, format)} at the latest</span>}
          </span>
          {run.status === 'failed' && <span className="wf-alert">{run.result_error || 'No reason recorded.'}</span>}
        </span>
      </button>
      <div className="wf-run-chat">
        {session && openChat ? (
          <button type="button" onClick={() => openChat(session)} title={session}>
            <MessageSquare aria-hidden />
            <span>
              {run.waiting_approval ? 'Review in chat' : 'Open chat'} · {chatName || session}
            </span>
          </button>
        ) : (
          <span>{chatName || session || 'Started outside chat'}</span>
        )}
        <Continue host={host} run={run} />
      </div>
      {open && <Steps host={host} active={active} run={run} revision={revision} />}
    </div>
  )
}

function RunList({
  host,
  active,
  offset,
  previous,
  next,
}: {
  host: Host
  active: boolean
  offset: number
  previous: () => void
  next: (offset: number) => void
}) {
  const { page, failure, retry } = usePage(host.iii, active, offset)
  const names = useChatNames(host.iii, active, page)
  if (failure === 'missing') {
    return (
      <EmptyState title="Workflows unavailable" description="Update the workflow worker to see runs across chats." />
    )
  }
  const end = offset + (page?.runs.length ?? 0)
  return (
    <>
      {failure && <Retry headline="Could not load workflows" retry={retry} />}
      {!failure && page?.approvals_unknown && (
        <div className="wf-run-line wf-faint" role="status">
          <span>Couldn't check for approvals. Runs that need you may show as running.</span>
          <Button variant="secondary" size="sm" onClick={retry}>
            Try again
          </Button>
        </div>
      )}
      {!page && !failure && <p role="status">Loading workflows…</p>}
      {page && !page.runs.length && !offset && (
        <EmptyState
          title="No workflow runs yet"
          description="A workflow runs a series of steps for you — try asking in chat, “Run a workflow to research a topic and draft a report.”"
        />
      )}
      {page && !page.runs.length && offset > 0 && <p role="status">There are no more runs on this page.</p>}
      {page && page.runs.length > 0 && (
        <List>
          {page.runs.map((run) => (
            <RunRow
              key={run.run_id}
              host={host}
              active={active}
              run={run}
              revision={page.details.get(run.run_id) ?? 0}
              chatName={names.get(run.caller_session_id ?? '')}
            />
          ))}
        </List>
      )}
      {(offset > 0 || (page && end < page.total)) && (
        <nav className="wf-run-pages" aria-label="Workflow pages">
          <Button size="sm" variant="secondary" disabled={!offset} onClick={previous}>
            Previous
          </Button>
          {page && page.runs.length > 0 && (
            <span>
              {offset + 1}–{end} of {page.total}
            </span>
          )}
          <Button
            size="sm"
            variant="secondary"
            disabled={!page || end >= page.total || end === offset}
            onClick={() => next(end)}
          >
            Next
          </Button>
        </nav>
      )}
    </>
  )
}

export function WorkflowsPage({ host, visible, panelSide, onRequestClose }: PageRenderProps & { host: Host }) {
  const active = usePageVisible(visible)
  const [offsets, setOffsets] = useState([0])
  const offset = offsets.at(-1) ?? 0
  return (
    <PageShell>
      <PageHeader icon={<Workflow />} title="Workflows" onClose={onRequestClose} />
      <PageBody side={panelSide}>
        <PageMain key={offset} className="wf-runs">
          <RunList
            host={host}
            active={active}
            offset={offset}
            previous={() => setOffsets(offsets.slice(0, -1))}
            next={(start) => setOffsets([...offsets, start])}
          />
        </PageMain>
      </PageBody>
    </PageShell>
  )
}
