/**
 * The page's state logic, free of React and of the console: what an activity
 * looks like, how the work is grouped, which state each view shows for which
 * response, and how a command preview classifies what it touches.
 */

import { askingOf } from './company'
import { machineCores } from './cores'
import type {
  ActivitySummary,
  AttentionAction,
  AttentionItem,
  Command,
  Explain,
  MachineNumbers,
  Preview,
  PreviewRequest,
  PreviewItem,
  ProjectRow,
  ResourcesSummary,
  RunState,
} from './types'

// --- state of one activity ------------------------------------------------------

export type Tone = 'run' | 'wait' | 'fail' | 'queued' | 'unknown' | 'done' | 'paused'

const ACTIVE = new Set(['pending', 'starting', 'running', 'waiting', 'paused', 'stopping', 'unknown'])

export function isActive(activity: Pick<ActivitySummary, 'observed_state'>): boolean {
  return ACTIVE.has(activity.observed_state)
}

export function toneOf(activity: Pick<ActivitySummary, 'observed_state'>): Tone {
  switch (activity.observed_state) {
    case 'running':
      return 'run'
    case 'waiting':
      return 'wait'
    case 'failed':
      return 'fail'
    case 'pending':
    case 'starting':
      return 'queued'
    case 'paused':
    case 'stopping':
    // Green says it finished: what somebody stopped did not.
    case 'stopped':
      return 'paused'
    case 'completed':
      return 'done'
    default:
      return 'unknown'
  }
}

const STATE_WORDS: Record<string, string> = {
  pending: 'Queued',
  starting: 'Starting',
  running: 'Running',
  waiting: 'Waiting',
  paused: 'Paused',
  stopping: 'Stopping',
  stopped: 'Stopped',
  completed: 'Finished',
  failed: 'Failed',
  unknown: 'Unknown',
}

/** What a command asked and did not happen: "Did not stop". An older entry kept no action. */
export function didNotWord(action: string): string {
  return action === 'settle' ? 'Did not do what was asked' : `Did not ${action.replace(/_/g, ' ')}`
}

export function stateWord(state: string): string {
  return STATE_WORDS[state] ?? 'Unknown'
}

export type GlyphName = 'agent' | 'workflow' | 'shell' | 'browser' | 'worker' | 'schedule' | 'port' | 'other'

export function glyphOf(kind: string): GlyphName {
  if (kind.startsWith('agent')) return 'agent'
  if (kind.startsWith('workflow')) return 'workflow'
  if (kind.startsWith('shell')) return 'shell'
  if (kind.startsWith('browser')) return 'browser'
  if (kind.startsWith('worker')) return 'worker'
  if (kind.startsWith('schedule') || kind.startsWith('cron')) return 'schedule'
  if (kind.startsWith('process')) return 'port'
  return 'other'
}

/** The chip "From iii cloud" (§7.11): the control plane says so with `from_cloud`. */
export function fromCloud(activity: Pick<ActivitySummary, 'from_cloud'>): boolean {
  return activity.from_cloud === true
}

/** A terminal agent is controlled through tmux, as far as its capabilities say, so it counts as managed. */
export function managedByIii(activity: Pick<ActivitySummary, 'management'> & { kind?: string }): boolean {
  return activity.management === 'managed' || activity.management === 'adopted' || activity.kind === 'terminal.agent'
}

/** The capabilities a row offers as buttons, in the order the page shows them. */
export const ROW_ACTIONS = ['run', 'pause', 'resume', 'stop', 'close', 'restart'] as const

export function rowActions(activity: Pick<ActivitySummary, 'capabilities' | 'management'>): string[] {
  if (!managedByIii(activity)) return []
  return ROW_ACTIONS.filter((a) => activity.capabilities.includes(a))
}

/** The button of an action in the detail's footer: "Run now", "Stop…", "Pause". */
export function actionButton(action: string): string {
  if (action === 'run') return 'Run now'
  return action === 'stop' || action === 'restart' ? `${actionWord(action)}…` : actionWord(action)
}

export function actionWord(action: string): string {
  return action.charAt(0).toUpperCase() + action.slice(1)
}

// --- grouping of the work -------------------------------------------------------

export type GroupKind = 'project' | 'other' | 'infrastructure' | 'scheduled' | 'completed'

export interface TreeNode {
  activity: ActivitySummary
  children: TreeNode[]
}

export interface Totals {
  count: number
  cpu: number
  rss: number
  hasCpu: boolean
  hasRss: boolean
}

export interface WorkGroup {
  id: string
  kind: GroupKind
  title: string
  projectId: string | null
  rows: ActivitySummary[]
  roots: TreeNode[]
  totals: Totals
  attention: number
}

function bucketOf(activity: ActivitySummary): GroupKind {
  if (activity.kind.startsWith('worker.')) return 'infrastructure'
  if (activity.kind.startsWith('schedule') || activity.provider === 'cron') return 'scheduled'
  return activity.project_id ? 'project' : 'other'
}

export function totalsOf(rows: ActivitySummary[]): Totals {
  const totals: Totals = { count: rows.length, cpu: 0, rss: 0, hasCpu: false, hasRss: false }
  for (const row of rows) {
    if (row.cpu_percent != null) {
      totals.cpu += row.cpu_percent
      totals.hasCpu = true
    }
    if (row.rss_bytes != null) {
      totals.rss += row.rss_bytes
      totals.hasRss = true
    }
  }
  return totals
}

/** Forest by `parent_id` inside one set of rows; a row whose parent is outside the set is a root. */
export function buildTree(rows: ActivitySummary[]): TreeNode[] {
  const nodes = new Map<string, TreeNode>(rows.map((a) => [a.id, { activity: a, children: [] }]))
  const roots: TreeNode[] = []
  for (const node of nodes.values()) {
    const parent = node.activity.parent_id ? nodes.get(node.activity.parent_id) : undefined
    if (parent && parent !== node) parent.children.push(node)
    else roots.push(node)
  }
  const byStart = (a: TreeNode, b: TreeNode) =>
    (a.activity.started_at ?? 0) - (b.activity.started_at ?? 0) || a.activity.id.localeCompare(b.activity.id)
  const sort = (list: TreeNode[]) => {
    list.sort(byStart)
    for (const n of list) sort(n.children)
  }
  sort(roots)
  return roots
}

export function flatten(roots: TreeNode[]): { node: TreeNode; depth: number }[] {
  const out: { node: TreeNode; depth: number }[] = []
  const walk = (list: TreeNode[], depth: number) => {
    for (const node of list) {
      out.push({ node, depth })
      walk(node.children, depth + 1)
    }
  }
  walk(roots, 0)
  return out
}

/**
 * The groups of the Work view: each project, work without a project,
 * Infrastructure (workers), Scheduled, and Recently completed.
 */
export function groupWork(
  active: ActivitySummary[],
  completed: ActivitySummary[],
  projects: ProjectRow[],
): WorkGroup[] {
  const names = new Map(projects.map((p) => [p.id, p.name || p.id]))
  const attention = new Map(projects.map((p) => [p.id, p.attention_count]))
  const buckets = new Map<string, WorkGroup>()
  const group = (id: string, kind: GroupKind, title: string, projectId: string | null): WorkGroup => {
    let g = buckets.get(id)
    if (!g) {
      g = { id, kind, title, projectId, rows: [], roots: [], totals: totalsOf([]), attention: 0 }
      buckets.set(id, g)
    }
    return g
  }
  for (const activity of active) {
    const kind = bucketOf(activity)
    if (kind === 'project' && activity.project_id) {
      const id = activity.project_id
      group(`project:${id}`, 'project', names.get(id) ?? id, id).rows.push(activity)
    } else if (kind === 'other') group('other', 'other', 'Other work', null).rows.push(activity)
    else if (kind === 'infrastructure') group('infrastructure', 'infrastructure', 'Infrastructure', null).rows.push(activity)
    else group('scheduled', 'scheduled', 'Scheduled', null).rows.push(activity)
  }
  for (const g of buckets.values()) {
    g.roots = buildTree(g.rows)
    g.totals = totalsOf(g.rows)
    g.attention = g.projectId ? (attention.get(g.projectId) ?? 0) : g.rows.reduce((n, a) => n + a.attention_count, 0)
  }
  const rank = (g: WorkGroup) => ({ project: 0, other: 1, infrastructure: 2, scheduled: 3, completed: 4 })[g.kind]
  const ordered = [...buckets.values()].sort(
    (a, b) => rank(a) - rank(b) || b.attention - a.attention || a.title.localeCompare(b.title),
  )
  if (completed.length > 0) {
    ordered.push({
      id: 'completed',
      kind: 'completed',
      title: 'Recently completed',
      projectId: null,
      rows: completed,
      roots: buildTree(completed),
      totals: totalsOf(completed),
      attention: 0,
    })
  }
  return ordered
}

export function summaryLine(active: ActivitySummary[]): string {
  const groups = groupWork(active, [], [])
  const projects = groups.filter((g) => g.kind === 'project').length
  const workers = active.filter((a) => a.kind.startsWith('worker.')).length
  const scheduled = active.filter((a) => bucketOf(a) === 'scheduled').length
  const parts = [projects > 0 ? `${active.length} active in ${projects} ${projects === 1 ? 'project' : 'projects'}` : `${active.length} active`]
  if (workers > 0) parts.push(`${workers} ${workers === 1 ? 'worker' : 'workers'}`)
  if (scheduled > 0) parts.push(`${scheduled} scheduled`)
  return parts.join(' · ')
}

// --- in the same folder -------------------------------------------------------------

/** Works in the same folder are told, and ask nothing: never in "Needs you", nor in a number. */
export const isTogether = (item: Pick<AttentionItem, 'kind'>) => item.kind === 'conflict'

const TOGETHER = 'control-plane:conflict:'

/** The others at work in the folder of a work, by its id: the machine says it once for the folder. */
export function togetherOf(items: readonly AttentionItem[]): Map<string, string[]> {
  return new Map(items.flatMap((i) => (i.activity_id && i.id.startsWith(TOGETHER) ? [[i.activity_id, i.id.slice(TOGETHER.length).split('|').filter((id) => id !== i.activity_id)]] : [])))
}

// --- needs you ------------------------------------------------------------------

const SEVERITY_RANK: Record<string, number> = { critical: 0, warning: 1, info: 2 }

/** Most urgent first; of the same urgency, who asks to receive on a channel after what is asked: anybody who finds the bot can ask. Then newest. */
export function sortQueue(items: AttentionItem[]): AttentionItem[] {
  return [...items].sort(
    (a, b) =>
      (SEVERITY_RANK[a.severity] ?? 3) - (SEVERITY_RANK[b.severity] ?? 3) ||
      Number(askingOf(a) != null) - Number(askingOf(b) != null) ||
      (b.created_at ?? 0) - (a.created_at ?? 0) ||
      a.id.localeCompare(b.id),
  )
}

const GLYPH_WORDS: Record<GlyphName, string> = {
  agent: 'Agent session',
  workflow: 'Workflow run',
  shell: 'Job',
  browser: 'Browser session',
  worker: 'Worker',
  schedule: 'Schedule',
  port: 'Process',
  other: 'Activity',
}

/** A kind of activity in words (`agent.session` is "Agent session"): the interface never shows a kind's id. */
export function kindWord(kind: string): string {
  return GLYPH_WORDS[glyphOf(kind)]
}

/** The activity an attention item is about: its live label, the label stored with the item, or a word for its kind. */
export function activityWord(item: Pick<AttentionItem, 'activity_kind' | 'activity_label'>, activity: Pick<ActivitySummary, 'label'> | null | undefined): string | null {
  if (activity?.label) return activity.label
  if (item.activity_label) return item.activity_label
  return item.activity_kind ? kindWord(item.activity_kind) : null
}

/** The question before a stop includes shared work: how many activities other work still uses. */
export function sharedWorkWarning(kept: number | undefined): string {
  if (kept === 1) return '1 activity is in use by other work. Stopping it can break what depends on it.'
  return `${kept ?? 'Some'} activities are in use by other work. Stopping them can break what depends on them.`
}

const KIND_WORDS: Record<string, string> = {
  approval: 'Approval',
  question: 'Question',
  failure: 'Failure',
  resource_warning: 'Resource warning',
  orphan: 'Orphan',
  action_required: 'Action needed',
}

export function attentionKindWord(kind: string): string {
  return KIND_WORDS[kind] ?? 'Needs you'
}

export type PinTone = 'fail' | 'warn' | 'ink'

export function pinToneOf(item: Pick<AttentionItem, 'severity' | 'kind'>): PinTone {
  if (item.severity === 'critical' || item.kind === 'failure') return 'fail'
  if (item.severity === 'warning') return 'warn'
  return 'ink'
}

export interface QueueEntry {
  item: AttentionItem
  pin: number
  tone: PinTone
  activity: ActivitySummary | null
}

/** The cards of the queue: the first `limit` items, numbered, each tied to its activity. */
export function queueEntries(items: AttentionItem[], activities: ActivitySummary[], limit: number) {
  const byId = new Map(activities.map((a) => [a.id, a]))
  const sorted = sortQueue(items)
  const shown: QueueEntry[] = sorted.slice(0, limit).map((item, index) => ({
    item,
    pin: index + 1,
    tone: pinToneOf(item),
    activity: item.activity_id ? (byId.get(item.activity_id) ?? null) : null,
  }))
  return { shown, more: Math.max(0, sorted.length - shown.length) }
}

/** Activity id → the pins that mark it on the map. */
export function pinsByActivity(entries: QueueEntry[]): Map<string, QueueEntry[]> {
  const map = new Map<string, QueueEntry[]>()
  for (const entry of entries) {
    const id = entry.item.activity_id
    if (!id) continue
    map.set(id, [...(map.get(id) ?? []), entry])
  }
  return map
}

// --- which state a view shows -----------------------------------------------------

export type ViewState = 'loading' | 'error' | 'empty' | 'ready'

export interface WorkLoad {
  loaded: boolean
  error: string | null
  activeCount: number
  completedCount: number
}

/** Loading until the first answer; an error only when there is nothing to show; empty when nothing runs. */
export function workViewState(load: WorkLoad): ViewState {
  if (load.error && !load.loaded) return 'error'
  if (!load.loaded) return 'loading'
  if (load.activeCount === 0 && load.completedCount === 0) return 'empty'
  return 'ready'
}

// --- the machine strip ------------------------------------------------------------

export type MachineTone = 'ok' | 'warn' | 'ghost'

export interface StripView {
  tone: MachineTone
  label: string
  /** Cores in use, of `cpuCount`. */
  cores: number | null
  cpuCount: number | null
  memoryUsed: number | null
  memoryTotal: number | null
  memoryFraction: number | null
  pressure: boolean
  needsSystemWorker: boolean
  /** The agent sessions, a subagent inside another apart, and how many of them work now. */
  agents: number | null
  agentsWorking: number
  cost: string | null
}

/** The strip while the machine starts: every number is still to be measured. */
export const STARTING_STRIP: StripView = { tone: 'ghost', label: 'Starting', cores: null, cpuCount: null, memoryUsed: null, memoryTotal: null, memoryFraction: null, pressure: false, needsSystemWorker: false, agents: null, agentsWorking: 0, cost: '—' }

export function costLabel(cost: ResourcesSummary['cost_today'] | undefined): string | null {
  if (!cost) return null
  if (typeof cost.usd === 'number') return `$${cost.usd.toFixed(2)}`
  if (typeof cost.tokens === 'number') return `${cost.tokens.toLocaleString('en-US')} tokens`
  return null
}

/** What spent today in one project, or in none: its own total, and who spent it. */
export interface SpentGroup {
  id: string | null
  name: string
  amount: string
  rows: { id: string; name: string; amount: string }[]
  /** What the list doesn't name, when that is money. */
  rest: string | null
}

/** Less than this is a rounding, not something spent. */
const A_CENT = 0.005

/**
 * What "Cost today" is made of: each project, the dearest first, and what is of no project last, so the parts are the
 * whole. Empty when nothing was spent, or when an older worker doesn't say.
 */
export function spentToday(summary: Pick<ResourcesSummary, 'cost_today' | 'by_project'> | null, projectName: (id: string) => string | null): SpentGroup[] {
  const total = summary?.cost_today
  if (!summary || !total?.spent) return []
  const spent = total.spent
  const group = (id: string | null, name: string, usd: number | null, tokens: number): SpentGroup => {
    const rows = spent.filter((s) => s.project_id === id)
    const left = (usd ?? 0) - rows.reduce((n, r) => n + (r.usd ?? 0), 0)
    return {
      id,
      name,
      amount: costLabel({ usd, tokens }) ?? '—',
      rows: rows.map((r) => ({ id: r.activity_id, name: r.name || 'Untitled', amount: costLabel(r) ?? '—' })),
      rest: left >= A_CENT ? `$${left.toFixed(2)}` : null,
    }
  }
  const projects = summary.by_project.filter((p) => (p.cost_today_usd ?? 0) > 0 || p.tokens_today > 0)
  const groups = projects
    .sort((a, b) => (b.cost_today_usd ?? 0) - (a.cost_today_usd ?? 0) || b.tokens_today - a.tokens_today)
    .map((p) => group(p.project_id, projectName(p.project_id) ?? p.project_id, p.cost_today_usd, p.tokens_today))
  const usd = (total.usd ?? 0) - projects.reduce((n, p) => n + (p.cost_today_usd ?? 0), 0)
  const tokens = (total.tokens ?? 0) - projects.reduce((n, p) => n + p.tokens_today, 0)
  if (usd >= A_CENT || tokens > 0) groups.push(group(null, 'No project', usd >= A_CENT || spent.some((s) => s.project_id === null && s.usd != null) ? Math.max(0, usd) : null, tokens))
  return groups
}

export function stripView(
  summary: Pick<ResourcesSummary, 'machine' | 'cost_today' | 'system_worker'> | null,
  active: ActivitySummary[],
): StripView {
  const machine: MachineNumbers | null = summary?.machine ?? null
  const pressureLevel = machine?.pressure ?? null
  const pressure = pressureLevel === 'warning' || pressureLevel === 'critical'
  const known = machine != null && (machine.cpu_percent != null || machine.memory_used != null)
  const used = machine?.memory_used ?? null
  const total = machine?.memory_total ?? null
  const agents = active.filter((a) => a.kind === 'agent.session' && !a.parent_id)
  return {
    tone: !known ? 'ghost' : pressure ? 'warn' : 'ok',
    label: !known ? 'Unknown' : pressure ? 'Under pressure' : 'Healthy',
    cores: machineCores(machine?.cpu_percent, machine?.cpu_count),
    cpuCount: machine?.cpu_count ?? null,
    memoryUsed: used,
    memoryTotal: total,
    memoryFraction: used != null && total ? Math.min(1, used / total) : null,
    pressure,
    needsSystemWorker: summary?.system_worker === 'missing',
    agents: agents.length,
    agentsWorking: agents.filter((a) => a.observed_state === 'running' && a.reason !== 'idle').length,
    cost: costLabel(summary?.cost_today),
  }
}

// --- the command preview ------------------------------------------------------------

export type BlastClass = 'stop' | 'keep' | 'aff' | 'skip'

export interface PreviewView {
  counts: { stop: number; keep: number; aff: number; skip: number }
  classes: Map<string, BlastClass>
  memoryBytes: number | null
  /** What it can't reach and goes on as it is. */
  left: PreviewItem[]
  hasShared: boolean
  needsApproval: boolean
  nothingToDo: boolean
}

/** A ticket and a conversation hold work and never run. */
const NOT_WORK = new Set(['ticket', 'message.thread'])

/** What goes on because an action can't be done there: not what had already ended, nor what never ran. */
export const leftOf = (preview: Pick<Preview, 'skipped'>): PreviewItem[] => preview.skipped.filter((i) => i.why !== 'terminal' && !NOT_WORK.has(i.kind ?? ''))

const DONE_TO: Record<string, string> = { stop: 'stopped', close: 'closed', pause: 'paused', resume: 'resumed', restart: 'restarted' }

/** Why something is left as it is, in words. A code is never shown; `message` is what its worker said. */
export function whyWords(code: string | null | undefined, action: string, message?: string | null): string {
  switch (code) {
    case 'observed':
      return 'iii only watches it'
    case 'provider_unavailable':
      return "its worker isn't connected"
    case 'not_adoptable':
      return 'its worker left'
    case 'not_observed':
      return 'already managed'
    case 'no_capability':
    case 'unsupported_action':
      return `can't be ${DONE_TO[action] ?? 'changed'} from here`
    case 'identity_changed':
      return 'its process changed since you looked'
    case 'permission_denied':
      return 'it belongs to another user of this machine'
    case 'not_stopped':
      return "it didn't end when it was told to"
    case 'call_failed':
    case 'bad_response':
    case 'system_unavailable':
      return "its worker didn't answer"
    default:
      return message?.trim().includes(' ') ? message.trim().replace(/\.$/, '') : "its worker didn't say why"
  }
}

/** "its worker isn't connected" as a sentence. */
export const sentence = (words: string): string => `${words.charAt(0).toUpperCase()}${words.slice(1)}.`

export function previewView(preview: Preview): PreviewView {
  const classes = new Map<string, BlastClass>()
  const put = (items: PreviewItem[], cls: BlastClass) => {
    for (const item of items) classes.set(item.activity_id, cls)
  }
  put(preview.skipped, 'skip')
  put(preview.impacted, 'aff')
  put(preview.kept_shared, 'keep')
  put(preview.will_apply, 'stop')
  return {
    counts: {
      stop: preview.will_apply.length,
      keep: preview.kept_shared.length,
      aff: preview.impacted.length,
      skip: preview.skipped.length,
    },
    classes,
    memoryBytes: preview.memory_in_use_bytes,
    left: leftOf(preview),
    hasShared: preview.kept_shared.length > 0,
    needsApproval: preview.requires_approval,
    nothingToDo: preview.will_apply.length === 0,
  }
}

/** What the stop preview says when nothing will apply: shared work kept back is not "nothing", nor is what can't be stopped. */
export function nothingToDoText(action: string, view: PreviewView): { headline: string; detail: string } {
  const kept = view.counts.keep
  const [one, ...more] = view.left
  if (kept === 0 && one) {
    if (more.length > 0) return { headline: `Nothing here can be ${DONE_TO[action] ?? 'changed'}`, detail: 'It all goes on as it is.' }
    return { headline: `${one.name || one.label || 'It'} goes on`, detail: `${sentence(whyWords(one.why, action))}${one.why === 'provider_unavailable' ? ' Try again when it is back.' : ''}` }
  }
  if (kept === 0) return { headline: `Nothing to ${action}`, detail: 'Everything in this selection is finished or not managed by iii.' }
  const [n, them] = kept === 1 ? ['1 item is', 'it'] : [`${kept} items are`, 'them']
  return {
    headline: 'Only shared work is left',
    detail: `${n} kept because other work uses ${them}. Tick Include shared work to stop ${them} too.`,
  }
}

/** How the counts moved when a stale preview was replaced. */
export function previewDelta(before: Preview, after: Preview): { stop: number; keep: number; aff: number; skip: number } {
  return {
    stop: after.will_apply.length - before.will_apply.length,
    keep: after.kept_shared.length - before.kept_shared.length,
    aff: after.impacted.length - before.impacted.length,
    skip: after.skipped.length - before.skipped.length,
  }
}

export type PreviewState =
  | { phase: 'loading' }
  | { phase: 'ready'; preview: Preview; changed: { stop: number; keep: number; aff: number; skip: number } | null }
  | { phase: 'running'; preview: Preview }
  | { phase: 'refused'; code: string; message: string }
  | { phase: 'done'; preview: Preview; command: Command; outcome: Outcome }

export type Outcome = 'completed' | 'partial' | 'failed' | 'awaiting_approval' | 'working'

export function outcomeOf(command: Pick<Command, 'status'>): Outcome {
  switch (command.status) {
    case 'completed':
      return 'completed'
    case 'partial':
      return 'partial'
    case 'failed':
    case 'refused':
      return 'failed'
    case 'awaiting_approval':
      return 'awaiting_approval'
    default:
      return 'working'
  }
}

export function refusalText(code: string, message: string): { headline: string; detail: string; next: 'policies' | 'again' | 'close' } {
  if (code === 'preview_expired') {
    return { headline: 'This preview expired', detail: 'Nothing was changed. Ask again to see the current picture.', next: 'again' }
  }
  if (code === 'not_found') {
    return { headline: 'It is no longer there', detail: 'The activity finished or was removed. Nothing was changed.', next: 'close' }
  }
  return { headline: 'Refused', detail: message || 'The control plane did not allow this.', next: code === 'forbidden' ? 'policies' : 'close' }
}

export type PreviewEvent =
  | { type: 'previewed'; preview: Preview }
  | { type: 'stale'; preview: Preview }
  | { type: 'refused'; code: string; message: string }
  | { type: 'confirm' }
  | { type: 'executed'; command: Command }
  | { type: 'reset' }

export function previewReducer(state: PreviewState, event: PreviewEvent): PreviewState {
  switch (event.type) {
    case 'reset':
      return { phase: 'loading' }
    case 'previewed':
      return { phase: 'ready', preview: event.preview, changed: null }
    case 'stale':
      return {
        phase: 'ready',
        preview: event.preview,
        changed: 'preview' in state && state.preview ? previewDelta(state.preview, event.preview) : null,
      }
    case 'refused':
      return { phase: 'refused', code: event.code, message: event.message }
    case 'confirm':
      return state.phase === 'ready' ? { phase: 'running', preview: state.preview } : state
    case 'executed':
      return 'preview' in state && state.preview
        ? { phase: 'done', preview: state.preview, command: event.command, outcome: outcomeOf(event.command) }
        : state
  }
}

/** The state of one request. What an earlier one left says nothing of the next. */
export interface Asked<R> {
  of: R | null
  state: PreviewState
}

/** `plan`: the preview a command ran from. What answers another request, or another plan of the same one, changes nothing. */
export function askedReducer<R>(asked: Asked<R>, { of, plan, event }: { of: R; plan?: string; event: PreviewEvent }): Asked<R> {
  if (event.type === 'reset') return { of, state: { phase: 'loading' } }
  const { state } = asked
  if (of !== asked.of || (plan != null && !('preview' in state && state.preview.preview_id === plan))) return asked
  return { of, state: previewReducer(state, event) }
}

export interface FailedResult {
  activity_id: string
  name: string | null
  /** What the machine said, for who tells the cases apart; never shown. */
  code: string | null
  reason: string
}

/** What a command did not do: by name, and why in words. */
export function failedResults(command: Pick<Command, 'results' | 'action'>, action = command.action ?? 'stop'): FailedResult[] {
  return (command.results ?? [])
    .filter((r) => r.status === 'refused' || r.status === 'failed')
    .map((r) => ({ activity_id: r.activity_id, name: r.name || null, code: r.reason ?? null, reason: whyWords(r.reason, action, r.message) }))
}

export function title(action: string, what: string, count?: number): string {
  return `${actionWord(action)} ${what}${count != null ? ` ${count}` : ''}`
}

// --- the path of one activity -------------------------------------------------------

/** Root first: the chain the control plane gives (nearest first) turned around, ending with the activity. */
export function pathOf(explain: Explain): { id: string; name: string; kind: string }[] {
  const chain = [...explain.chain].reverse().map((c) => ({ id: c.activity_id, name: c.name, kind: c.kind }))
  chain.push({ id: explain.activity.id, name: explain.activity.name, kind: explain.activity.kind })
  return chain
}

export function startedBy(explain: Explain): string {
  return explain.initiated_by.owner_type === 'user' ? 'You' : explain.initiated_by.name
}

export function impactCounts(explain: Explain): { stopsToo: number; losesTarget: number; keptShared: number } {
  const count = (effect: string) => explain.stop_impact.filter((i) => i.effect === effect).length
  return { stopsToo: count('stops_too'), losesTarget: count('loses_target'), keptShared: count('kept_shared') }
}

/** The relations list of `activities::get`, whichever shape the control plane answers with. */
export function relationsOf(
  relations: import('./types').GetResponse['relations'],
): import('./types').Relation[] {
  return Array.isArray(relations) ? relations : [...relations.outgoing, ...relations.incoming]
}

/** Actions that change something are confirmed through the command preview, never applied from the card. */
export function previewOf(item: AttentionItem, action: AttentionAction): Omit<PreviewRequest, 'title'> | null {
  const id = item.activity_id
  if (item.kind === 'resource_warning' && action.id === 'pause_background') return { action: 'pause', target: { selector: 'background' } }
  const previewed = (item.kind === 'orphan' && action.id === 'stop') || (item.kind === 'failure' && action.id === 'restart') || (item.kind === 'resource_warning' && (action.id === 'pause' || action.id === 'stop'))
  return previewed && id ? { action: action.id, target: { activity_id: id } } : null
}

