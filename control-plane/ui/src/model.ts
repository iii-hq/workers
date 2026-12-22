/**
 * The page's state logic, free of React and of the console: what an activity
 * looks like, how the work is grouped, which state each view shows for which
 * response, and how a command preview classifies what it touches.
 */

import { channelWord } from './company'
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
      return 'paused'
    case 'completed':
    case 'stopped':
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

// --- needs you ------------------------------------------------------------------

const SEVERITY_RANK: Record<string, number> = { critical: 0, warning: 1, info: 2 }

/** Most urgent first, then newest. */
export function sortQueue(items: AttentionItem[]): AttentionItem[] {
  return [...items].sort(
    (a, b) =>
      (SEVERITY_RANK[a.severity] ?? 3) - (SEVERITY_RANK[b.severity] ?? 3) ||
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
  schedule: 'Scheduled task',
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

// `cloud_user` is the person through iii cloud.
const RESOLVER_WORD: Record<string, string> = { user: 'you', cloud_user: 'you', agent: 'an agent', policy: 'a policy', cloud: 'iii cloud' }

/** Who closed an attention item; the control plane's own closures carry no origin suffix. */
export function resolverText(by: AttentionItem['resolved_by']): string {
  if (!by) return 'resolved'
  // The control plane's own closings carry `{type: system, reason}` with no actor.
  const type = by.actor?.type ?? by.type ?? ''
  if (type === 'system') return 'closed on its own'
  const who = RESOLVER_WORD[type] ?? (type || 'someone')
  const where = originWords(by)
  return where && where !== who ? `by ${who} · ${where}` : `by ${who}`
}

/** Where it was closed, never the raw origin: this machine, iii cloud or the channel itself (the actor names it). */
function originWords(by: NonNullable<AttentionItem['resolved_by']>): string | null {
  if (!by.origin || by.origin === 'local') return 'here'
  if (by.origin === 'cloud') return 'iii cloud'
  if (by.origin === 'channel') return by.actor?.id ? channelWord(by.actor.id) : null
  return by.origin
}

const KIND_WORDS: Record<string, string> = {
  approval: 'Approval',
  question: 'Question',
  failure: 'Failure',
  resource_warning: 'Resource warning',
  conflict: 'Conflict',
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
  status: RunState | null
}

/** Loading until the first answer; an error only when there is nothing to show; empty when nothing runs. */
export function workViewState(load: WorkLoad): ViewState {
  if (load.error && !load.loaded) return 'error'
  if (!load.loaded) return 'loading'
  if (load.status === 'starting' && load.activeCount === 0) return 'loading'
  if (load.activeCount === 0 && load.completedCount === 0) return 'empty'
  return 'ready'
}

/** The control plane is not answering: the last answer stays visible behind the error. */
export function isUnresponsive(load: Pick<WorkLoad, 'loaded' | 'error'>): boolean {
  return load.error != null
}

export function isCatchingUp(status: RunState | null): boolean {
  return status === 'reconciling'
}

// --- the machine strip ------------------------------------------------------------

export type MachineTone = 'ok' | 'warn' | 'ghost'

export interface StripView {
  tone: MachineTone
  label: string
  cpu: number | null
  memoryUsed: number | null
  memoryTotal: number | null
  memoryFraction: number | null
  pressure: boolean
  needsSystemWorker: boolean
  agents: number
  cost: string | null
}

export function costLabel(cost: ResourcesSummary['cost_today'] | undefined): string | null {
  if (!cost) return null
  if (typeof cost.usd === 'number') return `$${cost.usd.toFixed(2)}`
  if (typeof cost.tokens === 'number') return `${cost.tokens.toLocaleString('en-US')} tokens`
  return null
}

export function stripView(
  summary: Pick<ResourcesSummary, 'machine' | 'cost_today' | 'system_worker'> | null,
  active: ActivitySummary[],
  unresponsive = false,
): StripView {
  const machine: MachineNumbers | null = unresponsive ? null : (summary?.machine ?? null)
  const pressureLevel = machine?.pressure ?? null
  const pressure = pressureLevel === 'warning' || pressureLevel === 'critical'
  const known = machine != null && (machine.cpu_percent != null || machine.memory_used != null)
  const used = machine?.memory_used ?? null
  const total = machine?.memory_total ?? null
  return {
    tone: !known ? 'ghost' : pressure ? 'warn' : 'ok',
    label: !known ? 'Unknown' : pressure ? 'Under pressure' : 'Healthy',
    cpu: machine?.cpu_percent ?? null,
    memoryUsed: used,
    memoryTotal: total,
    memoryFraction: used != null && total ? Math.min(1, used / total) : null,
    pressure,
    needsSystemWorker: !unresponsive && summary?.system_worker === 'missing',
    agents: active.filter((a) => a.kind === 'agent.session' && !a.parent_id).length,
    cost: unresponsive ? null : costLabel(summary?.cost_today),
  }
}

/** The rolling CPU series the strip draws; the control plane keeps no series for the machine itself. */
export function pushSample(series: number[], value: number | null, keep = 30): number[] {
  if (value == null) return series
  return [...series, value].slice(-keep)
}

// --- the command preview ------------------------------------------------------------

export type BlastClass = 'stop' | 'keep' | 'aff' | 'skip'

export interface PreviewView {
  counts: { stop: number; keep: number; aff: number; skip: number }
  classes: Map<string, BlastClass>
  memoryBytes: number | null
  hasShared: boolean
  needsApproval: boolean
  nothingToDo: boolean
}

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
    hasShared: preview.kept_shared.length > 0,
    needsApproval: preview.requires_approval,
    nothingToDo: preview.will_apply.length === 0,
  }
}

function stubActivity(item: PreviewItem, project: string | null): ActivitySummary {
  return {
    id: item.activity_id,
    kind: 'other',
    label: item.label ?? 'Activity',
    name: item.name,
    provider: '',
    project_id: project,
    parent_id: null,
    root_id: null,
    owner: null,
    management: 'managed',
    desired_state: 'running',
    observed_state: 'running',
    health: 'healthy',
    reason: null,
    capabilities: [],
    started_at: null,
    finished_at: null,
    cpu_percent: null,
    rss_bytes: null,
    ports: null,
    attention_count: 0,
    cp_rev: 0,
  }
}

/** The touched activities on a small map of their own, what the preview colours. */
function blastActivities(preview: Preview, known: Map<string, ActivitySummary>): ActivitySummary[] {
  const items = [...preview.will_apply, ...preview.kept_shared, ...preview.impacted, ...preview.skipped]
  const seen = new Set<string>()
  const out: ActivitySummary[] = []
  for (const item of items) {
    if (seen.has(item.activity_id)) continue
    seen.add(item.activity_id)
    out.push(known.get(item.activity_id) ?? stubActivity(item, null))
  }
  return out
}

/** The touched work grouped like the Work view, titled by project name. */
export function blastGroups(preview: Preview, known: Map<string, ActivitySummary>, projects: ProjectRow[]): WorkGroup[] {
  return groupWork(blastActivities(preview, known), [], projects)
}

/** What the stop preview says when nothing will apply: shared work kept back is not "nothing". */
export function nothingToDoText(action: string, view: PreviewView): { headline: string; detail: string } {
  const kept = view.counts.keep
  if (kept === 0) return { headline: `Nothing to ${action}`, detail: 'Everything in this selection is finished or not managed by iii.' }
  const [n, them] = kept === 1 ? ['1 item is', 'it'] : [`${kept} items are`, 'them']
  return {
    headline: 'Only shared work is left',
    detail: `${n} kept because other work uses ${them}. Tick Include shared work to stop ${them} too.`,
  }
}

const SKIP_WHY: Record<string, string> = {
  no_capability: 'It cannot do this.',
  terminal: 'Already finished.',
  observed: 'iii does not manage it.',
}

export function skipReason(why: string | undefined): string {
  return (why && SKIP_WHY[why]) || 'Left out.'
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

/** The failed rows of a partly done command, in words. */
export function failedResults(command: Command): { activity_id: string; reason: string }[] {
  return (command.results ?? [])
    .filter((r) => r.status === 'refused' || r.status === 'failed')
    .map((r) => ({ activity_id: r.activity_id, reason: r.message || r.reason || 'It did not answer.' }))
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

