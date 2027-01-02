import { formatDuration, formatRelative } from '@iii-dev/console-ui/format'
import { z } from 'zod'
import { formatTokenCount } from './format'
import {
  type DagCounts,
  type NodeState,
  nodeStateSchema,
  type RunStatus,
  safeParseResponse,
  statusResponseSchema,
  tallyNodes,
} from './parsers'

/* ---------------- workflow::status {details:true} ---------------- */

const count = z.number().nullish()

/** A node's `harness::metrics` totals, or the run's total over every attempt. */
const usageSchema = z
  .object({
    complete: z.boolean().nullish(),
    input_tokens: count,
    output_tokens: count,
    cache_read_tokens: count,
    cache_write_tokens: count,
    reasoning_tokens: count,
    cost_usd: count,
    sessions: count,
    turns: count,
    unreported_generations: count,
  })
  .passthrough()
  .nullish()

const nodeDetailSchema = z
  .object({
    state: nodeStateSchema,
    label: z.string().nullish(),
    phase: z.string().nullish(),
    model: z.string().nullish(),
    profile: z.string().nullish(),
    session_id: z.string().nullish(),
    attempt: count,
    started_at: count,
    finished_at: count,
    last_generate_at: count,
    harness_status: z.string().nullish(),
    /** The session is observing: it waits on an observer's notification. */
    observing: z.boolean().nullish(),
    waiting_approval: z.boolean().nullish(),
    /** Deprecated alias of `observing`, sent by workers built before the rename. */
    expects_wake: z.boolean().nullish(),
    /** The longest `depends_on` path from a source: orders waiting nodes. */
    depth: count,
    usage: usageSchema,
  })
  .passthrough()

const phaseCountsSchema = z
  .object({
    total: z.number(),
    done: z.number(),
    failed: count,
    cancelled: count,
    running: count,
    skipped: count,
  })
  .passthrough()

export const runDetailsSchema = statusResponseSchema.extend({
  created_at: count,
  updated_at: count,
  phases: z.record(z.string(), phaseCountsSchema).nullish(),
  /** Summed by the worker over every node and attempt. */
  usage: usageSchema,
  node_details: z.record(z.string(), nodeDetailSchema).nullish(),
})
export type RunDetails = z.infer<typeof runDetailsSchema>

/** A snapshot the panel can show: `null` for an unknown (collected) run. */
export function parseRunDetails(value: unknown): (RunDetails & { status: RunStatus }) | null {
  const parsed = safeParseResponse(runDetailsSchema, value)
  return parsed?.status ? { ...parsed, status: parsed.status } : null
}

export const isLiveRun = (status: RunStatus) => status === 'running' || status === 'awaiting_nodes'

/* ---------------- which runs a chat started ---------------- */

export interface WorkflowRunRef {
  runId: string
  /** When it was started (`created_at`). */
  at: number
  /** The run's `title`: what the agent said the run is for. */
  title?: string
}

const runListSchema = z
  .object({
    runs: z.array(
      z
        .object({
          run_id: z.string(),
          status: z.string().nullish(),
          title: z.string().nullish(),
          created_at: count,
          updated_at: count,
        })
        .passthrough(),
    ),
  })
  .passthrough()

/**
 * The runs `workflow::list` names for a chat, newest first as the worker
 * lists them: the chat's own and its sub-agents'. `null` for a reply it
 * cannot read, so a failed list keeps the runs already shown.
 */
export function parseRunList(value: unknown): WorkflowRunRef[] | null {
  const parsed = safeParseResponse(runListSchema, value)
  return parsed
    ? parsed.runs.map((run) => ({ runId: run.run_id, at: run.created_at ?? 0, title: run.title || undefined }))
    : null
}

/* ---------------- one run, the way a person follows it ---------------- */

/** `v#it2` → loop pass 2 of `v`; `map#3` → fanout item 3 of `map`; `find#it2#3` → item 3 of `find` in loop pass 2. */
export function splitNodeUid(uid: string): { base: string; suffix?: string } {
  const match = /^([^#]+)((?:#it\d+)?(?:#\d+)?)$/.exec(uid)
  return match?.[2] ? { base: match[1], suffix: match[2] } : { base: uid }
}

export interface WorkflowNodeView {
  uid: string
  label: string
  /** `#it2` for a loop pass, `#3` for a fanout item, `#it2#3` for an item in a pass. */
  suffix?: string
  /** Empty for a node without a phase. */
  phase: string
  state: NodeState
  model?: string
  profile?: string
  sessionId?: string
  /** A session was reserved for it: a pending node with one is between attempts. */
  reserved: boolean
  startedAt?: number
  finishedAt?: number
  lastGenerateAt?: number
  /** Running, its session observing (waiting on an observer's notification). */
  parked: boolean
  waitingApproval?: boolean
  /** Running, its turn waiting on deferred calls: quiet, not idle. */
  awaitingFunctions: boolean
  tokens: number | null
  costUsd: number | null
  /** A settled node has a generation that reported no usage: tokens and cost are lower bounds. */
  atLeast: boolean
  error?: string
}

export interface WorkflowPhaseView {
  phase: string
  done: number
  total: number
  failed: number
  cancelled: number
  running: number
  skipped: number
  /** Empty for a phase whose nodes the status left out. */
  nodes: WorkflowNodeView[]
}

export interface WorkflowRunView {
  runId: string
  title: string
  status: RunStatus
  live: boolean
  /** Held by `workflow::pause`: its running nodes finish, no new one starts. */
  paused: boolean
  createdAt?: number
  updatedAt?: number
  counts: DagCounts
  tokens: number | null
  costUsd: number | null
  /** The run's total misses an attempt or counts one only in part: tokens and cost are lower bounds. */
  atLeast: boolean
  error?: string
  /** Phases with no listed node first, then in order of first appearance; empty until a read with details. */
  phases: WorkflowPhaseView[]
  nodeCount: number
  /** Nodes the status left without details (it describes at most 100). */
  unlisted: number
}

const sum = (values: (number | null)[]): number | null => {
  const known = values.filter((value) => value !== null)
  return known.length ? known.reduce((a, b) => a + b, 0) : null
}

function usageTokens(usage: z.infer<typeof usageSchema>): number | null {
  if (!usage) return null
  // Nothing generated in a session that was read: a measured zero. A session
  // the metrics could not find (`sessions: 0`) is an unknown count.
  if (usage.turns === 0 && (usage.sessions ?? 1) > 0) return 0
  // No counter known is an unknown count, never 0.
  return sum([
    usage.input_tokens ?? null,
    usage.output_tokens ?? null,
    usage.cache_read_tokens ?? null,
    usage.cache_write_tokens ?? null,
  ])
}

/**
 * A run's name from its node labels: the one label, the words the labels
 * start with, or the first label and how many others.
 */
export function labelTitle(nodes: readonly { label: string }[]): string | undefined {
  const labels = [...new Set(nodes.map((node) => node.label))]
  if (labels.length <= 1) return labels[0]
  let shared = labels[0]
  for (const label of labels) {
    while (!label.startsWith(shared)) shared = shared.slice(0, -1)
  }
  // Keep whole words only: `KAN-` out of `KAN-6 …` and `KAN-7 …` names nothing.
  if (/\w/.test(labels[0].charAt(shared.length))) {
    shared = shared.slice(0, Math.max(0, shared.lastIndexOf(' ')))
  }
  shared = shared.replace(/[\s·:,;-]+$/, '')
  return shared.length >= 3 ? shared : `${labels[0]} +${labels.length - 1}`
}

export function buildRunView(ref: WorkflowRunRef, status: RunDetails & { status: RunStatus }): WorkflowRunView {
  const details = Object.entries(status.node_details ?? {})
  const nodes = details
    .map(([uid, detail]) => {
      const { base, suffix } = splitNodeUid(uid)
      const view: WorkflowNodeView = {
        uid,
        label: detail.label ?? base,
        suffix,
        phase: detail.phase ?? '',
        state: detail.state,
        model: detail.model ?? undefined,
        profile: detail.profile ?? undefined,
        // Only a send that reached the harness stamps `started_at`; a reserved node's session does not exist yet.
        sessionId: detail.started_at != null ? (detail.session_id ?? undefined) : undefined,
        reserved: detail.session_id != null,
        startedAt: detail.started_at ?? undefined,
        finishedAt: detail.finished_at ?? undefined,
        lastGenerateAt: detail.last_generate_at ?? undefined,
        parked: detail.state === 'running' && (detail.observing === true || detail.expects_wake === true),
        waitingApproval: detail.waiting_approval === true,
        awaitingFunctions: detail.harness_status === 'awaiting_functions',
        tokens: usageTokens(detail.usage),
        costUsd: detail.usage?.cost_usd ?? null,
        // A running node's in-flight generation has no usage until it lands:
        // its counts grow anyway, so only a settled node reads as a bound.
        atLeast: detail.state !== 'running' && (detail.usage?.unreported_generations ?? 0) > 0,
        error: status.node_errors?.[uid],
      }
      return { view, base, depth: detail.depth ?? 0 }
    })
    // Started nodes in start order; waiting ones behind them, sources first.
    .sort(
      (a, b) =>
        (a.view.startedAt ?? Number.POSITIVE_INFINITY) - (b.view.startedAt ?? Number.POSITIVE_INFINITY) ||
        a.depth - b.depth ||
        a.base.localeCompare(b.base, undefined, { numeric: true }) ||
        // Pass, then item, by number: `#1`, `#it1#0`, `#it1#10`.
        (a.view.suffix ?? '').localeCompare(b.view.suffix ?? '', undefined, { numeric: true }),
    )
    .map((node) => node.view)

  const phaseView = (phase: string): WorkflowPhaseView => ({
    phase,
    done: 0,
    total: 0,
    failed: 0,
    cancelled: 0,
    running: 0,
    skipped: 0,
    nodes: [],
  })
  const phases: WorkflowPhaseView[] = []
  for (const node of nodes) {
    let group = phases.find((phase) => phase.phase === node.phase)
    if (!group) {
      group = phaseView(node.phase)
      phases.push(group)
    }
    group.nodes.push(node)
  }
  // The status describes at most 100 nodes, done ones last: a phase none of
  // them names still gets its header, ahead of the phases that started later.
  // shortcut: such phases keep the status's key order, not the run's; order
  // them by the definition if several missing at once read out of order.
  if (details.length > 0)
    phases.unshift(
      ...Object.keys(status.phases ?? {})
        .filter((name) => !phases.some((group) => group.phase === name))
        .map(phaseView),
    )
  for (const group of phases) {
    const listed = status.phases?.[group.phase]
    // Nodes without a phase are not in the status's `phases`: count them here.
    const counted = listed
      ? // The status's `failed` includes its `cancelled`.
        { ...listed, failed: (listed.failed ?? 0) - (listed.cancelled ?? 0) }
      : tallyNodes(Object.fromEntries(group.nodes.map((node) => [node.uid, node.state])))
    group.total = counted.total
    group.done = counted.done
    group.running = counted.running ?? 0
    group.failed = counted.failed
    group.cancelled = counted.cancelled ?? 0
    group.skipped = counted.skipped ?? 0
  }

  const nodeCount = Object.keys(status.nodes).length
  return {
    runId: ref.runId,
    title: ref.title ?? labelTitle(nodes) ?? `Run ${ref.runId.slice(0, 10)}`,
    status: status.status,
    live: isLiveRun(status.status),
    paused: status.paused === true,
    createdAt: status.created_at ?? undefined,
    updatedAt: status.updated_at ?? undefined,
    counts: tallyNodes(status.nodes),
    tokens: usageTokens(status.usage),
    costUsd: status.usage?.cost_usd ?? null,
    atLeast: status.usage?.complete === false,
    error: status.result_error ?? undefined,
    phases,
    nodeCount,
    unlisted: Math.max(0, nodeCount - nodes.length),
  }
}

/* ---------------- row copy ---------------- */

export type WorkflowTone = 'accent' | 'alert' | 'warn' | 'ink' | 'ok' | 'ghost'
export interface WorkflowMark {
  tone: WorkflowTone
  pulse?: boolean
  text: string
}

/** A running node counts as idle once its model has been quiet this long. */
const IDLE_AFTER_MS = 60_000

/** The dot and word at a node row's end: how long it took, or what it waits on. */
export function nodeMark(node: WorkflowNodeView, now: number): WorkflowMark {
  if (node.state === 'done') {
    return {
      tone: 'ok',
      text:
        node.startedAt !== undefined && node.finishedAt !== undefined
          ? formatDuration(node.finishedAt - node.startedAt)
          : 'done',
    }
  }
  if (node.state === 'failed') return { tone: 'alert', text: 'failed' }
  if (node.state === 'cancelled') return { tone: 'warn', text: 'cancelled' }
  if (node.state === 'skipped') return { tone: 'ghost', text: 'skipped' }
  if (node.state === 'pending') return { tone: 'ghost', text: 'pending' }
  if (node.waitingApproval) return { tone: 'warn', text: 'Needs approval' }
  if (node.parked) return { tone: 'ink', text: 'parked' }
  if (!node.awaitingFunctions && node.lastGenerateAt !== undefined && now - node.lastGenerateAt >= IDLE_AFTER_MS)
    return {
      tone: 'warn',
      text: `idle ${formatRelative(node.lastGenerateAt, now)}`,
    }
  return {
    tone: 'accent',
    pulse: true,
    text: node.startedAt !== undefined ? formatRelative(node.startedAt, now) : 'running',
  }
}

/** The dot and word at a run row's end. */
export function runMark(run: WorkflowRunView, now: number): WorkflowMark {
  if (run.live && run.paused) return { tone: 'warn', text: 'paused' }
  if (run.live) return { tone: 'accent', pulse: true, text: 'running' }
  if (run.status === 'failed') return { tone: 'alert', text: 'failed' }
  if (run.status === 'cancelled') return { tone: 'warn', text: 'cancelled' }
  return {
    tone: 'ok',
    text: run.updatedAt !== undefined ? formatRelative(run.updatedAt, now) : '',
  }
}

const formatUsd = (usd: number) => `$${usd.toFixed(usd < 1 ? 3 : 2)}`

const facts = (parts: (string | null | undefined | false)[]) => parts.filter(Boolean).join(' · ')

/** `codex/gpt-6-luna · 36k tokens · $0.42`; the profile goes in the row's tooltip. */
export function nodeFacts(node: WorkflowNodeView): string {
  const atLeast = node.atLeast ? '≥' : ''
  return facts([
    node.model,
    node.tokens !== null && `${atLeast}${formatTokenCount(node.tokens)} tokens`,
    node.costUsd !== null && node.costUsd > 0 && `${atLeast}${formatUsd(node.costUsd)}`,
  ])
}

/**
 * A run lists its nodes under a header per phase once two phases name them. It
 * rests on the definition's phases alone, so a loop pass never flips the list.
 */
export const groupsByPhase = (run: WorkflowRunView): boolean => run.phases.filter((phase) => phase.phase).length > 1

/** The phase a live run is at: started, not all settled. Its name is in ink. */
export const phaseCurrent = (run: WorkflowRunView, phase: WorkflowPhaseView) => {
  const settled = phase.done + phase.failed + phase.cancelled + phase.skipped
  return (
    run.live &&
    settled < phase.total &&
    // A node a retry put back to pending keeps its session: its phase stays current.
    (settled + phase.running > 0 || phase.nodes.some((node) => node.reserved))
  )
}

/** A phase opens by itself while current, or to show why a node of it failed. */
export const phaseOpens = (run: WorkflowRunView, phase: WorkflowPhaseView) =>
  phaseCurrent(run, phase) || phase.failed > 0

/** A phase header's mark: going while a node runs, then failed, cancelled or done. */
export function phaseState(phase: WorkflowPhaseView) {
  if (phase.running > 0) return 'running'
  if (phase.failed > 0) return 'failed'
  if (phase.cancelled > 0) return 'cancelled'
  return phase.done + phase.skipped === phase.total ? 'done' : 'pending'
}

/** The mark a phase leads with: its state, and the going one while a live run waits at it between attempts. */
export const phaseMark = (run: WorkflowRunView, phase: WorkflowPhaseView) => {
  const state = phaseState(phase)
  // Only a retry's wait holds a session; a loop's next pass or a DAG wait does not.
  return state === 'pending' && run.live && phase.nodes.some((node) => node.state === 'pending' && node.reserved)
    ? 'running'
    : state
}

/** `1 failed · 1 cancelled · 1 skipped · 1/4` at a phase header's end. */
export function phaseFacts(phase: WorkflowPhaseView): string {
  return facts([
    phase.failed > 0 && `${phase.failed} failed`,
    phase.cancelled > 0 && `${phase.cancelled} cancelled`,
    phase.skipped > 0 && `${phase.skipped} skipped`,
    `${phase.done}/${phase.total}`,
  ])
}

/** A label under its phase header, the phase left out: `explore:code` under `explore` reads `code`. */
export function underPhase(label: string, phase: string): string {
  if (!phase || !label.toLowerCase().startsWith(phase.toLowerCase())) return label
  const rest = label.slice(phase.length)
  const cut = rest.replace(/^[\s·:,;-]+/, '')
  // Only a separator ends the phase: `tests` under `test` keeps its name.
  return cut && cut !== rest ? cut : label
}

/** The one node of a phase that has nothing else to show: its header and its row read as one line. */
export const solePhaseNode = (phase: WorkflowPhaseView): WorkflowNodeView | null =>
  phase.total === 1 && phase.nodes.length === 1 ? phase.nodes[0] : null

/** A one-node phase's line: the node's own name first when the phase does not already say it, then its facts. */
export function phaseNodeLine(run: WorkflowRunView, node: WorkflowNodeView): string {
  const own = underPhase(nodeLabel(run, node), node.phase)
  return facts([own.toLowerCase() !== node.phase.toLowerCase() && own, nodeFacts(node)])
}

/**
 * The one node of a run that has nothing else to show: a single node, no loop
 * pass or fanout item, none left out. Such a run reads as one row.
 */
export function soleNode(run: WorkflowRunView): WorkflowNodeView | null {
  const nodes = run.phases.flatMap((phase) => phase.nodes)
  if (nodes.length !== 1 || run.unlisted > 0 || run.nodeCount !== 1) return null
  return nodes[0]
}

/** A one-node run's line: the node's model, tokens and cost, then how long the run took. */
export function soleFacts(run: WorkflowRunView, node: WorkflowNodeView): string {
  return facts([
    nodeFacts(node),
    !run.live &&
      run.createdAt !== undefined &&
      run.updatedAt !== undefined &&
      formatDuration(run.updatedAt - run.createdAt),
  ])
}

/**
 * A node's label under its run: the run's name left out when the label starts
 * with it (`KAN-9 batch r1w1 tests` under `KAN-9 batch r1w1` reads `tests`).
 */
export function nodeLabel(run: WorkflowRunView, node: WorkflowNodeView): string {
  const rest = node.label.startsWith(run.title) ? node.label.slice(run.title.length).replace(/^[\s·:,;-]+/, '') : ''
  return rest || node.label
}

/**
 * What a node row says under its label: its phase first when the run has
 * several and the label does not already name it, then its facts.
 */
export function nodeLine(run: WorkflowRunView, node: WorkflowNodeView): string {
  const named = nodeLabel(run, node).toLowerCase()
  const phase = run.phases.length > 1 && node.phase && !named.startsWith(node.phase.toLowerCase()) && node.phase
  return facts([phase, nodeFacts(node)])
}

/**
 * `test → check · 290k tokens · 1m 52s` for a finished run, `2/4 done ·
 * 1 running · 1 failed · 290k tokens` for one still going or with failures.
 */
export function runFacts(run: WorkflowRunView): string {
  const { counts } = run
  const failed = counts.failed + counts.cancelled
  const atLeast = run.atLeast ? '≥' : ''
  const settled = counts.done + counts.skipped === counts.total && failed === 0
  const named = run.phases.map((phase) => phase.phase).filter(Boolean)
  const shape = !settled
    ? `${counts.done}/${counts.total} done`
    : named.length > 1
      ? named.join(' → ')
      : counts.total > 1
        ? `${counts.total} nodes`
        : null
  return facts([
    shape,
    counts.running > 0 && `${counts.running} running`,
    failed > 0 && `${failed} failed`,
    counts.skipped > 0 && `${counts.skipped} skipped`,
    run.tokens !== null && `${atLeast}${formatTokenCount(run.tokens)} tokens`,
    run.costUsd !== null && run.costUsd > 0 && `${atLeast}${formatUsd(run.costUsd)}`,
    !run.live &&
      run.createdAt !== undefined &&
      run.updatedAt !== undefined &&
      formatDuration(run.updatedAt - run.createdAt),
  ])
}
