/**
 * The Workflow section of the chat's Context panel: the runs the chat and
 * its sub-agents started, newest first, each folding its nodes under a
 * header per phase. The console draws the header from `setSummary`.
 */

import type { ContextSectionProps, ContextSectionSummary, Host } from '@iii-dev/console-ui'
import { Bot, ChevronRight, Pause, Play } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { nodeMark, runFacts, runMark, soleFacts, soleNode, type WorkflowRunView } from '../lib/run-view'
import { capRows, Row, RowAction, ShowMore } from './row'
import { Line, WorkflowStatus, WorkflowSteps } from './steps'
import { useWorkflowRuns } from './use-runs'

const SECTION_CAP = 3

type SectionHost = Pick<Host, 'iii' | 'chat'>

/** Adds the section where the console has the slot; `undefined` on an older console. */
export function registerWorkflowSection(host: Host): (() => void) | undefined {
  function Render(props: ContextSectionProps) {
    return <WorkflowSection {...props} host={host} />
  }
  return host.chat?.registerContextSection?.({ id: 'workflow', title: 'Workflow', order: 450, render: Render })
}

/** `1 failed · 2 completed`, leaving out the parts that are zero. */
function plural(parts: [number, string, string][]): string | undefined {
  const text = parts
    .filter(([n]) => n > 0)
    .map(([n, one, many]) => `${n} ${n === 1 ? one : many}`)
    .join(' · ')
  return text || undefined
}

export function WorkflowSection({
  host,
  sessionId,
  active,
  open = true,
  isStreaming,
  setSummary,
}: ContextSectionProps & { host: SectionHost }) {
  const workflow = useWorkflowRuns({ iii: host.iii, sessionId, active, open, isStreaming })
  const [expanded, setExpanded] = useState<Record<string, boolean>>({})
  const setOpen = (key: string, value: boolean) => setExpanded((current) => ({ ...current, [key]: value }))
  const workflowRows = capRows(workflow.runs, SECTION_CAP, !!expanded.workflow)
  const runsWith = (status: string) => workflow.runs.filter((run) => run.status === status).length
  const liveRuns = workflow.runs.filter((run) => run.live).length
  const failedRuns = runsWith('failed')
  const count = workflow.runs.length
  const brief = plural([
    [failedRuns, 'failed', 'failed'],
    [runsWith('cancelled'), 'cancelled', 'cancelled'],
    [runsWith('completed'), 'completed', 'completed'],
  ])
  const live = liveRuns > 0 ? `${liveRuns} running` : undefined
  const tone: ContextSectionSummary['tone'] = failedRuns > 0 ? 'alert' : undefined
  useEffect(() => {
    setSummary({ count, empty: count === 0, brief, tone, live })
  }, [setSummary, count, brief, tone, live])

  const chat = host.chat
  const onOpenNode = (id: string) => (chat?.openConversation ?? chat?.selectConversation)?.(id)
  return (
    <>
      {workflowRows.shown.map((run, index) => {
        const runKey = `workflow-run:${run.runId}`
        const runOpen = expanded[runKey] ?? (run.live || run.status === 'failed' || index === 0)
        return (
          <WorkflowRunItem
            key={run.runId}
            iii={host.iii}
            run={run}
            active={active}
            open={runOpen}
            onToggle={() => setOpen(runKey, !runOpen)}
            expanded={expanded}
            onSetOpen={setOpen}
            onOpenNode={onOpenNode}
          />
        )
      })}
      <ShowMore
        hidden={workflowRows.hidden}
        expanded={!!expanded.workflow}
        total={workflow.runs.length}
        cap={SECTION_CAP}
        onToggle={() => setOpen('workflow', !expanded.workflow)}
      />
      {workflow.earlier > 0 ? (
        <p className="wf-ctx-note">
          {workflow.earlier} earlier {workflow.earlier === 1 ? 'run' : 'runs'} not listed
        </p>
      ) : null}
    </>
  )
}

/** A run's control calls (`workflow::pause`, `resume`, `skip`): the keys in flight, and the last refusal. */
function useRunControl(iii: SectionHost['iii'], runId: string) {
  const [busy, setBusy] = useState<ReadonlySet<string>>(new Set())
  const [refused, setRefused] = useState<string>()
  const control = (key: string, functionId: string, payload: Record<string, unknown> = {}) => {
    setBusy((keys) => new Set(keys).add(key))
    setRefused(undefined)
    const done = () =>
      setBusy((keys) => {
        const rest = new Set(keys)
        rest.delete(key)
        return rest
      })
    // The live poll shows the new state.
    iii.call(functionId, { run_id: runId, ...payload }).then(done, (error: unknown) => {
      done()
      setRefused(error instanceof Error ? error.message : String(error))
    })
  }
  return { busy, refused, control }
}

/** The run row's key among its controls, which no node uid can be: node ids hold no `.`. */
const RUN_CONTROL = '.run'

/**
 * One run. A run of one node is that node's row and opens its session; a
 * larger run is a row that folds its nodes, in the order they ran, under a
 * header per phase when it has two or more; a phase of one node is that
 * node's row. A live run's row pauses or resumes it, and each of its waiting
 * or running nodes skips.
 */
function WorkflowRunItem({
  iii,
  run,
  active,
  open,
  onToggle,
  expanded,
  onSetOpen,
  onOpenNode,
}: {
  iii: SectionHost['iii']
  run: WorkflowRunView
  active: boolean
  open: boolean
  onToggle: () => void
  /** The section's open state, by key: phases and "Show more". */
  expanded: Record<string, boolean>
  onSetOpen: (key: string, open: boolean) => void
  onOpenNode: (sessionId: string) => void
}) {
  const now = Date.now()
  const runControl = useRunControl(iii, run.runId)
  const sole = soleNode(run)
  if (sole) {
    const sessionId = sole.sessionId
    const error = sole.error ?? run.error
    return (
      <Row
        icon={<Bot aria-hidden />}
        label={run.title}
        title={[run.title, sole.profile, run.runId, error].filter(Boolean).join(' · ')}
        ariaLabel={sessionId ? `Open ${run.title} in a new panel (${run.status})` : `${run.title} (${run.status})`}
        disabled={!sessionId}
        onActivate={sessionId ? () => onOpenNode(sessionId) : undefined}
        description={<Line error={error} text={soleFacts(run, sole)} />}
        meta={<WorkflowStatus mark={run.live ? nodeMark(sole, now) : runMark(run, now)} />}
      />
    )
  }
  // A refusal is about the live run; the run's own error wins once it ends.
  const refused = run.live ? runControl.refused : undefined
  return (
    <>
      <Row
        icon={<ChevronRight aria-hidden className={open ? 'wf-ctx-chevron wf-ctx-open' : 'wf-ctx-chevron'} />}
        label={run.title}
        title={[run.title, run.runId, run.error].filter(Boolean).join(' · ')}
        ariaLabel={`${run.title} (${run.status})`}
        aria-expanded={open}
        onActivate={onToggle}
        description={<Line error={run.error ?? refused} text={runFacts(run)} />}
        meta={<WorkflowStatus mark={runMark(run, now)} />}
        actions={
          run.live ? (
            <RowAction
              label={`${run.paused ? 'Resume' : 'Pause'} ${run.title}`}
              busy={runControl.busy.has(RUN_CONTROL)}
              onClick={() => runControl.control(RUN_CONTROL, run.paused ? 'workflow::resume' : 'workflow::pause')}
            >
              {run.paused ? <Play aria-hidden /> : <Pause aria-hidden />}
            </RowAction>
          ) : undefined
        }
      />
      {/* The row's text sits in its button, which a screen reader does not read: announce
          only the refusal, so polled facts and the run's error stay quiet. */}
      <span role="status" className="wf-sr-only">
        {refused}
      </span>
      {open ? (
        <WorkflowSteps
          run={run}
          active={active}
          expanded={expanded}
          onSetOpen={onSetOpen}
          onOpenNode={onOpenNode}
          runControl={{
            busy: runControl.busy,
            skip: (node) => runControl.control(node, 'workflow::skip', { node }),
          }}
        />
      ) : null}
    </>
  )
}
