import { StatusDot } from '@iii-dev/console-ui'
import uiClasses from '@iii-dev/console-ui/ui-classes'
import { Bot, Check, LoaderCircle, SkipForward, X } from '@iii-workers/icons'
import { type CSSProperties, Fragment, useEffect, useState } from 'react'
import {
  groupsByPhase,
  nodeFacts,
  nodeLabel,
  nodeLine,
  nodeMark,
  phaseCurrent,
  phaseFacts,
  phaseMark,
  phaseNodeLine,
  phaseOpens,
  phaseState,
  solePhaseNode,
  underPhase,
  type WorkflowMark,
  type WorkflowNodeView,
  type WorkflowPhaseView,
  type WorkflowRunView,
} from '../lib/run-view'
import { capRows, Row, RowAction, ShowMore } from './row'

/** A run, or one phase of it, lists this many nodes before "Show N more". */
const WORKFLOW_NODE_CAP = 8
/** A row one level in: a run's nodes, or its phases. */
const NESTED_ROW = { '--iii-ui-tree-depth': 1 } as CSSProperties
/** A row two levels in: the nodes of a phase. */
const PHASE_NODE_ROW = { '--iii-ui-tree-depth': 2 } as CSSProperties

/** Times and "idle" move on by themselves this often while a run goes on. */
const CLOCK_MS = 5_000

function useClock(running: boolean): number {
  const [, tick] = useState(0)
  useEffect(() => {
    if (!running) return
    const timer = window.setInterval(() => {
      if (!document.hidden) tick((n) => n + 1)
    }, CLOCK_MS)
    return () => window.clearInterval(timer)
  }, [running])
  return Date.now()
}

/** The dot and word at a workflow row's end, as a sub-agent row has them; no dot where a leading mark already says it. */
export function WorkflowStatus({ mark, dot = true }: { mark: WorkflowMark; dot?: boolean }) {
  const quiet = mark.tone === 'ok' || mark.tone === 'ghost'
  return (
    <>
      {dot ? <StatusDot tone={mark.tone} pulse={mark.pulse} /> : null}
      {mark.text ? <span className={quiet ? uiClasses.treeItemMeta : 'wf-ctx-mark'}>{mark.text}</span> : null}
    </>
  )
}

/** A row's second line: the error in alert, else its facts. */
export function Line({ error, text }: { error?: string; text?: string }) {
  if (error) return <span className="wf-ctx-truncate wf-ctx-alert">{error}</span>
  return text ? <span className="wf-ctx-truncate">{text}</span> : null
}

type SkipControl = {
  busy: ReadonlySet<string>
  skip: (uid: string) => void
}

export function WorkflowSteps({
  run,
  active,
  expanded,
  onSetOpen,
  onOpenNode,
  runControl,
}: {
  run: WorkflowRunView
  /** The steps are in sight: only then do their times move on. */
  active: boolean
  expanded: Record<string, boolean>
  onSetOpen: (key: string, open: boolean) => void
  onOpenNode?: (sessionId: string) => void
  runControl?: SkipControl
}) {
  const now = useClock(run.live && active)
  const grouped = groupsByPhase(run)
  // A run, or each phase of it, caps its rows on its own.
  const list = (nodes: WorkflowNodeView[], phase: string, style: CSSProperties) => {
    const key = `workflow-nodes:${run.runId}:${phase}`
    const rows = capRows(nodes, WORKFLOW_NODE_CAP, !!expanded[key])
    return (
      <>
        {rows.shown.map((node) => (
          <WorkflowNodeRow
            key={node.uid}
            run={run}
            node={node}
            grouped={grouped}
            style={style}
            now={now}
            onOpenNode={onOpenNode}
            runControl={runControl}
          />
        ))}
        <ShowMore
          style={style}
          hidden={rows.hidden}
          expanded={!!expanded[key]}
          total={nodes.length}
          cap={WORKFLOW_NODE_CAP}
          onToggle={() => onSetOpen(key, !expanded[key])}
        />
      </>
    )
  }
  return (
    <>
      {!grouped
        ? list(
            run.phases.flatMap((phase) => phase.nodes),
            '',
            NESTED_ROW,
          )
        : run.phases.map((phase) => {
            // Nodes without a phase sit beside the headers.
            if (!phase.phase) return <Fragment key="">{list(phase.nodes, '', NESTED_ROW)}</Fragment>
            const sole = solePhaseNode(phase)
            if (sole)
              return (
                <WorkflowNodeRow
                  key={phase.phase}
                  run={run}
                  node={sole}
                  grouped
                  phase={phase}
                  style={NESTED_ROW}
                  now={now}
                  onOpenNode={onOpenNode}
                  runControl={runControl}
                />
              )
            const key = `workflow-phase:${run.runId}:${phase.phase}`
            // A phase whose nodes the status left out has nothing to fold.
            const phaseOpen = phase.nodes.length ? (expanded[key] ?? phaseOpens(run, phase)) : undefined
            return (
              <Fragment key={phase.phase}>
                <WorkflowPhaseRow
                  run={run}
                  phase={phase}
                  open={phaseOpen}
                  onToggle={() => onSetOpen(key, !phaseOpen)}
                />
                {phaseOpen ? list(phase.nodes, phase.phase, PHASE_NODE_ROW) : null}
              </Fragment>
            )
          })}
      {run.phases.length > 0 && run.unlisted > 0 ? (
        <p className="wf-ctx-note wf-ctx-note-nested">
          {run.unlisted} more {run.unlisted === 1 ? 'node' : 'nodes'} not listed
        </p>
      ) : null}
    </>
  )
}

/** A phase's leading mark: a glyph once settled or while the run is at it, the panel's dot while it waits. */
const PHASE_MARKS = {
  running: <LoaderCircle aria-hidden className={`${uiClasses.spin} wf-ctx-accent`} />,
  failed: <X aria-hidden className="wf-ctx-alert" />,
  cancelled: <X aria-hidden className="wf-ctx-warn" />,
  done: <Check aria-hidden className="wf-ctx-ok" />,
  pending: <StatusDot tone="ghost" />,
}

/** A phase of a run: its mark, its name and done/total (in ink while current); folds its nodes. */
function WorkflowPhaseRow({
  run,
  phase,
  open,
  onToggle,
}: {
  run: WorkflowRunView
  phase: WorkflowPhaseView
  /** Unset when the phase lists no nodes: the header folds nothing. */
  open?: boolean
  onToggle: () => void
}) {
  const state = phaseState(phase)
  const mark = phaseMark(run, phase)
  const current = phaseCurrent(run, phase)
  return (
    <Row
      style={NESTED_ROW}
      icon={PHASE_MARKS[mark]}
      label={<span className={current ? undefined : 'wf-ctx-faint'}>{phase.phase}</span>}
      ariaLabel={[
        `${phase.phase} phase`,
        phase.failed > 0 && `${phase.failed} failed`,
        phase.cancelled > 0 && `${phase.cancelled} cancelled`,
        phase.skipped > 0 && `${phase.skipped} skipped`,
        `${phase.done} of ${phase.total} done (${state})`,
      ]
        .filter(Boolean)
        .join(', ')}
      aria-expanded={open}
      aria-current={mark === 'running' ? 'step' : undefined}
      data-workflow-phase={state}
      disabled={open === undefined}
      onActivate={open === undefined ? undefined : onToggle}
      meta={<span className={current ? 'wf-ctx-mark wf-ctx-num' : uiClasses.treeItemMeta}>{phaseFacts(phase)}</span>}
    />
  )
}

/**
 * A node of a run; under a phase header its label leaves the phase out. The
 * only node of a phase stands for both: the phase's mark and name, its own line.
 */
function WorkflowNodeRow({
  run,
  node,
  grouped,
  phase,
  style,
  now,
  onOpenNode,
  runControl,
}: {
  run: WorkflowRunView
  node: WorkflowNodeView
  grouped: boolean
  /** The phase this node is the only one of: the row stands for both. */
  phase?: WorkflowPhaseView
  style: CSSProperties
  now: number
  onOpenNode?: (sessionId: string) => void
  runControl?: SkipControl
}) {
  const named = nodeLabel(run, node)
  const current = !!phase && phaseCurrent(run, phase)
  const label = phase ? (
    <span className={current ? undefined : 'wf-ctx-faint'}>{phase.phase}</span>
  ) : grouped ? (
    underPhase(named, node.phase)
  ) : (
    named
  )
  const name = node.suffix ? `${named} ${node.suffix}` : named
  const sessionId = onOpenNode && node.sessionId
  const mark = nodeMark(node, now)
  const leading = phase && phaseMark(run, phase)
  const line = phase ? phaseNodeLine(run, node) : (grouped ? nodeFacts(node) : nodeLine(run, node)) || node.uid
  const state = node.state === 'running' && node.waitingApproval ? 'needs approval' : node.state
  const action = sessionId ? `Open ${name} in a new panel (${state})` : `${name} (${state})`
  const skippable = run.live && (node.state === 'running' || node.state === 'pending')
  return (
    <Row
      style={style}
      icon={leading ? PHASE_MARKS[leading] : <Bot aria-hidden />}
      // Passes and items share the label, so their suffix stays out of its ellipsis.
      label={
        node.suffix ? (
          <span className="wf-ctx-suffixed">
            <span className="wf-ctx-truncate">{label}</span>
            <span className="wf-ctx-suffix">{node.suffix}</span>
          </span>
        ) : (
          label
        )
      }
      title={[node.label, node.profile, node.uid, node.error].filter(Boolean).join(' · ')}
      ariaLabel={phase ? `${phase.phase} phase, ${action}` : action}
      aria-current={leading === 'running' ? 'step' : undefined}
      data-workflow-phase={phase ? phaseState(phase) : undefined}
      disabled={!sessionId}
      onActivate={sessionId && onOpenNode ? () => onOpenNode(sessionId) : undefined}
      description={node.error || line ? <Line error={node.error} text={line} /> : undefined}
      // The leading spinner says only "going": an idle or parked node keeps its dot.
      meta={<WorkflowStatus mark={mark} dot={!phase || (node.state === 'running' && !mark.pulse)} />}
      actions={
        skippable && runControl ? (
          <RowAction
            label={`Skip ${name}`}
            busy={runControl.busy.has(node.uid)}
            onClick={() => runControl.skip(node.uid)}
          >
            <SkipForward aria-hidden />
          </RowAction>
        ) : undefined
      }
    />
  )
}
