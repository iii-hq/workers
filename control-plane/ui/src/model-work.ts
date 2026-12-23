/**
 * The rules of the Work tab of direction B, free of React: how one row reads
 * (name, status, started by, quick actions), how the work groups per project
 * with its folds, how a large tree stays readable, which columns have something
 * to show and how the flat sorted view gets its paths.
 */

import {
  isTerminalAgent,
  isTicket,
  matchesStartedBy,
  type OriginKey,
  originKey,
  ORIGIN_WORD,
  rootOf,
  terminalStatus,
  terminalWaiting,
  ticketColumn,
  ticketHasNoAgent,
  ticketKey,
  ticketTitle,
} from './company'
import { inOutsidePart, isOutside, outsideActions, outsideKind, outsideStartedBy, outsideStatus, outsideTitle } from './model-outside'
import { buildTree, didNotWord, isActive, managedByIii, rowActions, type TreeNode, totalsOf, type Totals } from './model'
import type { ActivitySummary, AttentionItem, Heavy, ProjectRow } from './types'
import type { ScheduleSort } from './schedules-model'

// --- what a row is ---------------------------------------------------------------------

export type RowKind =
  | 'agent'
  | 'subagent'
  | 'workflow'
  | 'step'
  | 'shell'
  | 'devserver'
  | 'browser'
  | 'schedule'
  | 'worker'
  | 'ticket'
  | 'terminal'
  | 'message'
  | 'outsideport'
  | 'outsideproc'
  | 'container'
  | 'other'

export function isScheduled(a: Pick<ActivitySummary, 'kind' | 'provider'>): boolean {
  return a.kind.startsWith('schedule') || a.provider === 'cron'
}

export function isWorker(a: Pick<ActivitySummary, 'kind'>): boolean {
  return a.kind.startsWith('worker.')
}

/** Parts of other work, and what holds work without doing it (a ticket, a schedule): never "running". */
const NEVER_RUNS = new Set(['workflow.node', 'worker.instance', 'process.listener', 'process.outside', 'container', 'message.thread', 'ticket', 'schedule'])
const IN_PROGRESS = new Set(['starting', 'running', 'stopping'])

/**
 * The one definition of "running" in the Console, the rule of
 * `control-plane::summary::get` (summary.rs): work in progress now. What
 * waits, is paused, is queued, sits idle at its prompt or is an orphan does
 * not run. `tests/fixtures/running.json` holds both to the same answers.
 */
export function countsAsRunning(a: Pick<ActivitySummary, 'id' | 'kind' | 'observed_state' | 'reason'>, orphans?: ReadonlySet<string>): boolean {
  return IN_PROGRESS.has(a.observed_state) && a.reason !== 'idle' && !NEVER_RUNS.has(a.kind) && !orphans?.has(a.id)
}

/** A ticket with no agent offers "Assign" in its status line, wide or narrow. */
export function offersAssign(rk: RowKind, detail: string | null): boolean {
  return rk === 'ticket' && detail === 'No agent yet'
}

/** Which row of work-B §5.4 an activity is; `parent` tells a Subagent from an Agent session. */
export function rowKindOf(a: ActivitySummary, parent: ActivitySummary | null): RowKind {
  if (isTicket(a.kind)) return 'ticket'
  if (isTerminalAgent(a.kind)) return 'terminal'
  if (a.kind === 'message.thread') return 'message'
  const outside = outsideKind(a)
  if (outside === 'port') return 'outsideport'
  if (outside === 'process') return 'outsideproc'
  if (outside === 'container') return 'container'
  if (isWorker(a)) return 'worker'
  if (isScheduled(a)) return 'schedule'
  if (a.kind === 'workflow.node' || a.kind === 'workflow.step') return 'step'
  if (a.kind.startsWith('workflow')) return 'workflow'
  if (a.kind.startsWith('browser')) return 'browser'
  if (a.kind.startsWith('shell')) return (a.ports?.length ?? 0) > 0 ? 'devserver' : 'shell'
  if (a.kind.startsWith('agent')) return parent && parent.kind.startsWith('agent') ? 'subagent' : 'agent'
  return 'other'
}

const KIND_WORDS: Record<RowKind, string> = {
  agent: 'Agent session',
  subagent: 'Subagent',
  workflow: 'Workflow run',
  step: 'Step',
  shell: 'Shell job',
  devserver: 'Dev server',
  browser: 'Browser session',
  schedule: 'Scheduled task',
  worker: 'Worker',
  ticket: 'Ticket',
  terminal: 'Terminal agent',
  message: 'Conversation',
  outsideport: 'Port',
  outsideproc: 'Process',
  container: 'Container',
  other: 'Activity',
}

export function rowKindWord(kind: RowKind): string {
  return KIND_WORDS[kind]
}

/** What a row is called: its own name in bold, never its kind, and a short grey word after it. */
export function rowTitle(a: ActivitySummary, rk: RowKind): { name: string; sub: string | null; mono: boolean } {
  if (rk === 'ticket') return { name: ticketTitle(a), sub: ticketKey(a), mono: false }
  if (rk === 'outsideport' || rk === 'outsideproc' || rk === 'container') {
    const o = outsideTitle(a)
    return { name: o.title, sub: o.sub ?? null, mono: Boolean(o.mono) }
  }
  return { name: a.name || a.label || rowKindWord(rk), sub: null, mono: rk === 'shell' || rk === 'devserver' }
}

/** The kind and the name of a row by itself, with its parent looked up. */
export const rowKindIn = (a: ActivitySummary, byId: ReadonlyMap<string, ActivitySummary>): RowKind => rowKindOf(a, a.parent_id ? (byId.get(a.parent_id) ?? null) : null)
export const nameIn = (a: ActivitySummary, byId: ReadonlyMap<string, ActivitySummary>): string => rowTitle(a, rowKindIn(a, byId)).name

export type KindFilter = 'all' | 'agent' | 'subagent' | 'workflow' | 'step' | 'shell' | 'devserver' | 'browser'

export const KIND_FILTER: { value: KindFilter; label: string; plural: string }[] = [
  { value: 'all', label: 'All kinds', plural: '' },
  { value: 'agent', label: 'Agent sessions', plural: 'Agent sessions' },
  { value: 'subagent', label: 'Subagents', plural: 'Subagents' },
  { value: 'workflow', label: 'Workflow runs', plural: 'Workflow runs' },
  { value: 'step', label: 'Steps', plural: 'Steps' },
  { value: 'shell', label: 'Shell jobs', plural: 'Shell jobs' },
  { value: 'devserver', label: 'Dev servers', plural: 'Dev servers' },
  { value: 'browser', label: 'Browser sessions', plural: 'Browser sessions' },
]

export function kindPlural(filter: KindFilter): string | null {
  return KIND_FILTER.find((k) => k.value === filter)?.plural || null
}

// --- state of a row --------------------------------------------------------------------

export type DotTone = 'accent' | 'warn' | 'alert' | 'ink' | 'ghost' | 'ok'

export interface Status {
  dot: DotTone
  /** A hollow ring (pending, starting, unknown) instead of a fill. */
  hollow: boolean
  pulse: boolean
  word: string
  detail: string | null
}

export interface StatusContext {
  orphan: boolean
  heavy: Heavy | null
  waitsOn: 'approval' | 'question' | null
  /** A terminal agent waits in its pane. */
  terminalWaits: boolean
  /** A ticket with no agent under it. */
  noAgent: boolean
  /** The step a failed run stopped at. */
  step?: string | null
  now: number
}

export function minutesWord(from: number | null | undefined, now: number): string | null {
  if (from == null) return null
  const minutes = Math.max(0, Math.round((now - from) / 60000))
  if (minutes < 60) return `${minutes} min`
  const hours = Math.round(minutes / 60)
  if (hours < 48) return `${hours} h`
  return `${Math.round(hours / 24)} d`
}

export function statusOf(a: ActivitySummary, kind: RowKind, ctx: StatusContext): Status {
  const base = (dot: DotTone, word: string, detail: string | null = null, opts: Partial<Status> = {}): Status => ({ dot, hollow: false, pulse: false, word, detail, ...opts })
  // A row that ended says how, whatever its kind: the live words below are for what lives.
  const ended = a.observed_state === 'completed' || a.observed_state === 'stopped' || a.observed_state === 'failed'
  if (isOutside(a) && !ended) {
    const o = outsideStatus(a, ctx.terminalWaits)
    return base(o.tone, o.word, o.detail, { pulse: o.pulse, hollow: a.observed_state === 'unknown' })
  }
  if (a.did_not && !ended) return base('warn', didNotWord(a.did_not.action), minutesWord(a.did_not.since, ctx.now))
  if (kind === 'terminal' && !ended) {
    const t = terminalStatus(a, ctx.terminalWaits)
    if (a.observed_state === 'unknown') return base('ghost', t.word, t.detail, { hollow: true })
    const waits = terminalWaiting(a, ctx.terminalWaits)
    return base(waits ? 'warn' : t.word === 'Idle' ? 'ghost' : 'accent', t.word, t.detail, { pulse: waits, hollow: t.word === 'Idle' })
  }
  if (kind === 'ticket' && !ended) {
    const column = ticketColumn(a)
    const dot: DotTone = ctx.noAgent || a.observed_state === 'pending' ? 'ink' : 'accent'
    return base(dot, column, ctx.noAgent ? 'No agent yet' : null, { hollow: ctx.noAgent || a.observed_state === 'pending' })
  }
  if (ctx.orphan && !ended) return base('ink', 'Orphan', 'session ended')
  if (a.management === 'observed' && !ended) return base('accent', 'Running', 'observed')
  // A saved schedule's record waits for its next run: say when, not "Waiting".
  if (kind === 'schedule' && (a.observed_state === 'waiting' || a.observed_state === 'running')) return base('ink', 'Scheduled', nextRun(a, ctx.now), { hollow: true })
  switch (a.observed_state) {
    case 'pending':
      return base('ink', 'Queued', a.queue_position != null ? `waits for a slot · ${a.queue_position}` : 'waits for a slot', { hollow: true })
    case 'starting':
      return base('ink', 'Starting', null, { hollow: true })
    case 'waiting':
      // Amber is only for what waits for the person: a session at rest is idle, a run between steps just waits.
      if (ctx.waitsOn === 'question') return base('warn', 'Waits for your answer', null, { pulse: true })
      if (ctx.waitsOn === 'approval') return base('warn', 'Waits for your OK', null, { pulse: true })
      if (a.attention_count > 0) return base('warn', 'Waits for you', null, { pulse: true })
      return base('ghost', kind === 'agent' || kind === 'subagent' ? 'Idle' : kind === 'message' ? 'Answered' : 'Waiting', null, { hollow: true })
    case 'paused':
      return base('ink', 'Paused')
    case 'stopping':
      return base('ink', 'Stopping…')
    case 'failed':
      return base('alert', 'Failed', ctx.step ?? null)
    case 'completed':
    case 'stopped': {
      const ago = minutesWord(a.finished_at, ctx.now)
      const word = a.unfinished ? 'Unfinished' : a.observed_state === 'completed' ? 'Finished' : kind === 'schedule' ? 'Removed' : 'Stopped'
      return base(word === 'Finished' ? 'ok' : 'ink', word, ago ? `${ago} ago` : null)
    }
    case 'unknown':
      return base('ghost', "Can't see it", kind === 'worker' ? disconnectedSince(a, ctx.now) : 'worker disconnected', { hollow: true })
    default:
      break
  }
  // Running.
  if (a.reason === 'idle') return base('ghost', 'Idle', null, { hollow: true })
  if (kind === 'message') return a.attention_count > 0 ? base('warn', 'Waits for you', null, { pulse: true }) : base('ghost', 'Answered', null, { hollow: true })
  if (kind === 'worker') return base('ok', 'Connected')
  if (ctx.heavy) return base('warn', ctx.heavy.why === 'memory' ? 'Using a lot of memory' : 'Using a lot of CPU')
  if (kind === 'devserver') return base('accent', 'Listening', a.used_by_count ? `used by ${a.used_by_count}` : null)
  if (kind === 'browser') return base('accent', 'Open', a.ports?.[0] != null ? `:${a.ports[0]}` : null)
  return base('accent', 'Running')
}

export function nextRun(a: Pick<ActivitySummary, 'next_run_at'>, now: number): string | null {
  if (a.next_run_at == null) return null
  const minutes = Math.max(0, Math.round((a.next_run_at - now) / 60000))
  if (minutes < 60) return `next run in ${minutes} min`
  const hours = Math.round(minutes / 60)
  return hours < 24 ? `next run in ${hours} h` : `next run in ${Math.round(hours / 24)} d`
}

export function disconnectedSince(a: Pick<ActivitySummary, 'last_seen_at'>, now: number): string | null {
  const w = minutesWord(a.last_seen_at, now)
  return w ? `${w} ago` : null
}

// --- started by ------------------------------------------------------------------------

export interface StartedBy {
  /** A glyph name the view maps: an origin, the parent's kind, an eye or iii. */
  glyph: OriginKey | 'ticket-key' | 'parent' | 'seen' | 'iii' | 'docker'
  word: string
  narrow: string
  /** The starter ended: struck through. */
  ended: boolean
}

/** The cell of a row: only a root shows its origin; children show their parent. */
export function startedByCell(a: ActivitySummary, parent: ActivitySummary | null, rk: RowKind): StartedBy | null {
  if (rk === 'worker') return { glyph: 'iii', word: 'iii', narrow: 'by iii', ended: false }
  const outside = outsideStartedBy(a)
  if (outside) return { glyph: outside.glyph, word: outside.word, narrow: outside.narrow, ended: false }
  if (a.management === 'observed' && !isTerminalAgent(a.kind)) return { glyph: 'seen', word: 'Seen by iii', narrow: 'seen by iii', ended: false }
  if (rk === 'terminal') return { glyph: 'terminal', word: 'Terminal', narrow: 'by Terminal', ended: false }
  if (parent) {
    const prk = rowKindOf(parent, null)
    if (prk === 'ticket') {
      const key = ticketKey(parent)
      return { glyph: 'ticket-key', word: key, narrow: `by ${key}`, ended: false }
    }
    const name = rowTitle(parent, prk).name
    return { glyph: 'parent', word: name, narrow: `by ${name}`, ended: false }
  }
  if (a.parent_id) {
    // The starter is not in the list: it ended.
    return { glyph: 'parent', word: 'Ended', narrow: 'by an ended session', ended: true }
  }
  const key = originKey(a.started_from)
  // A schedule says who saved it like any root; "Schedule" only when nothing says (an observed cron tick).
  if (!key) return rk === 'schedule' ? { glyph: 'schedule', word: 'Schedule', narrow: 'by Schedule', ended: false } : null
  return { glyph: key, word: ORIGIN_WORD[key], narrow: key === 'you' ? 'by you' : `by ${ORIGIN_WORD[key]}`, ended: false }
}

// --- quick actions ----------------------------------------------------------------------

export type QuickId = 'pause' | 'resume' | 'stop' | 'close' | 'restart' | 'run_now' | 'open_port' | 'open_pane' | 'open_ticket' | 'assign' | 'open_worker' | 'open_terminal'

export interface QuickAction {
  id: QuickId
  label: string
}

/** What only opens, shows or copies: it asks nothing of the machine. */
const OPENS: ReadonlySet<string> = new Set(['details', 'uses', 'session', 'chat', 'open_worker', 'open_cloud', 'open_terminal', 'open_port', 'open_pane', 'open_ticket', 'copy_command', 'ask', 'message', 'assign'])

export function actsOnMachine(id: string): boolean {
  return !OPENS.has(id)
}

const QUICK_LABEL: Record<QuickId, string> = {
  pause: 'Pause',
  resume: 'Resume',
  stop: 'Stop',
  close: 'Close',
  restart: 'Restart',
  run_now: 'Run now',
  open_port: 'Open port',
  open_pane: 'Open pane',
  open_ticket: 'Open ticket',
  assign: 'Assign to agent',
  open_worker: 'Open worker',
  open_terminal: 'Open in terminal',
}

export function quickLabel(id: QuickId): string {
  return QUICK_LABEL[id]
}

/** Up to two quick buttons; destructive ones open the preview, they never act. */
export function quickActions(a: ActivitySummary, rk: RowKind, opts: { noAgent: boolean; orphan: boolean }): QuickAction[] {
  const caps = rowActions(a)
  const q = (ids: QuickId[]): QuickAction[] => ids.map((id) => ({ id, label: QUICK_LABEL[id] }))
  const has = (c: string) => caps.includes(c)
  if (isOutside(a)) return outsideActions(a).map((o) => ({ id: o.id as QuickId, label: o.id === 'stop' ? 'Stop' : o.label }))
  if (rk === 'terminal') return q(['open_pane', ...(has('stop') ? (['stop'] as QuickId[]) : [])])
  if (rk === 'ticket') return q(opts.noAgent ? ['open_ticket', 'assign'] : ['open_ticket'])
  if (a.management === 'observed') return []
  if (a.observed_state === 'unknown') return []
  if (a.observed_state === 'stopping') return []
  if (a.observed_state === 'failed') return has('restart') ? q(['restart']) : []
  if (a.observed_state === 'paused') return q([has('resume') ? 'resume' : null, has('stop') ? 'stop' : null].filter(Boolean) as QuickId[])
  if (rk === 'step') return []
  if (opts.orphan) return has('stop') ? q(['stop']) : []
  if (rk === 'browser') return has('close') ? q(['close']) : has('stop') ? q(['stop']) : []
  if (rk === 'schedule') return q([has('run') ? 'run_now' : null, has('pause') ? 'pause' : null].filter(Boolean) as QuickId[])
  if (rk === 'worker') return has('restart') ? q(['restart']) : []
  if (rk === 'devserver') return q([a.ports?.length ? 'open_port' : null, has('stop') ? 'stop' : null].filter(Boolean) as QuickId[])
  if (rk === 'subagent') return has('stop') ? q(['stop']) : []
  return q([has('pause') ? 'pause' : null, has('stop') ? 'stop' : null].filter(Boolean) as QuickId[])
}

export type MenuId =
  | 'details'
  | 'run_now'
  | 'session'
  | 'pause'
  | 'resume'
  | 'stop'
  | 'close'
  | 'restart'
  | 'copy_command'
  | 'open_port'
  | 'uses'
  | 'open_worker'
  | 'adopt'
  | 'keep'
  | 'ask'
  | 'message'
  | 'chat'
  | 'assign'
  | 'open_pane'
  | 'open_ticket'
  | 'open_cloud'
  | 'open_terminal'

export interface MenuItem {
  id: MenuId
  label: string
  disabled?: boolean
  /** A faint disabled line, not an action. */
  note?: boolean
  separatorBefore?: boolean
}

const MENU_LABEL: Record<MenuId, string> = {
  details: 'Open details',
  session: 'Open session',
  run_now: 'Run now',
  pause: 'Pause',
  resume: 'Resume',
  stop: 'Stop…',
  close: 'Close',
  restart: 'Restart…',
  copy_command: 'Copy command',
  open_port: 'Open port',
  uses: 'Show what uses it',
  open_worker: 'Open worker',
  adopt: 'Adopt',
  keep: 'Keep',
  ask: 'Ask about this',
  message: 'Message…',
  chat: 'Open chat',
  assign: 'Assign to agent…',
  open_pane: 'Open pane',
  open_ticket: 'Open ticket',
  open_cloud: 'Open in iii cloud',
  open_terminal: 'Open in terminal',
}

/** The ⋯ menu of a row (work-B §5.4 and empresa §1.9): what the kind offers, then Ask, Message and Open chat. */
export function menuItems(a: ActivitySummary, rk: RowKind, opts: { orphan: boolean; fromCloud: boolean; noAgent: boolean }): MenuItem[] {
  const caps = a.capabilities
  const m = (ids: MenuId[]): MenuItem[] => ids.map((id) => ({ id, label: MENU_LABEL[id] }))
  const out: MenuItem[] = []
  if (isOutside(a)) {
    out.push(...m(['details']))
    for (const o of outsideActions(a)) out.push(...m([o.id === 'stop' ? 'stop' : o.id === 'restart' ? 'restart' : o.id === 'open_port' ? 'open_port' : 'open_terminal']))
    if (a.kind === 'process.outside' || a.kind === 'process.listener') out.push(...m(['copy_command']))
    return out
  }
  if (rk === 'terminal') {
    out.push(...m(['open_pane', 'details']))
    for (const [cap, id] of [['pause', 'pause'], ['resume', 'resume'], ['stop', 'stop'], ['close', 'close']] as const) {
      if (caps.includes(cap)) out.push(...m([id]))
    }
    out.push({ id: 'ask', label: MENU_LABEL.ask, separatorBefore: true })
    if (caps.includes('message')) out.push({ id: 'message', label: MENU_LABEL.message })
    return out
  }
  if (rk === 'ticket') {
    out.push(...m(opts.noAgent ? ['details', 'assign', 'ask', 'open_ticket'] : ['details', 'ask', 'open_ticket']))
    return out
  }
  out.push(...m(['details']))
  if (rk === 'agent') out.push(...m(['session']))
  for (const [cap, id] of [['run', 'run_now'], ['pause', 'pause'], ['resume', 'resume'], ['stop', 'stop'], ['close', 'close'], ['restart', 'restart']] as const) {
    if (managedByIii(a) && caps.includes(cap) && !(rk === 'step')) out.push(...m([id]))
  }
  if (rk === 'shell' || rk === 'devserver') out.push(...m(['copy_command']))
  if (rk === 'devserver') out.push(...m(['open_port', 'uses']))
  if (rk === 'worker') out.push(...m(['open_worker']))
  if (rk === 'workflow' && opts.fromCloud) out.push(...m(['open_cloud']))
  if (opts.orphan) out.push(...m(['keep']))
  if (a.management === 'observed') out.push(...m(['adopt']))
  if (rk === 'agent' || rk === 'subagent') {
    out.push({ id: 'ask', label: MENU_LABEL.ask, separatorBefore: true })
    if (caps.includes('message')) out.push({ id: 'message', label: MENU_LABEL.message })
    out.push({ id: 'chat', label: MENU_LABEL.chat })
  } else out.push({ id: 'ask', label: MENU_LABEL.ask, separatorBefore: true })
  return out
}

/** A row whose work is not on the machine any more, while it keeps its place under a hand: it ended, and offers nothing. */
export const endedRow = (a: ActivitySummary): ActivitySummary => ({ ...a, observed_state: 'completed', finished_at: null, capabilities: [], ports: null, uses_ports: null, cpu_percent: null, rss_bytes: null, attention_count: 0 })

// --- grouping per project ----------------------------------------------------------------

export interface ProjectGroup {
  id: string
  title: string
  projectId: string | null
  roots: TreeNode[]
  rowCount: number
  finished: ActivitySummary[]
  totals: Totals
  running: number
  needYou: number
}

export interface WorkGroups {
  projects: ProjectGroup[]
  other: ProjectGroup | null
  workers: ActivitySummary[]
}

function groupOf(id: string, title: string, projectId: string | null, rows: ActivitySummary[], finished: ActivitySummary[], needYou: number, orphans: ReadonlySet<string>): ProjectGroup {
  const roots = buildTree(rows)
  return {
    id,
    title,
    projectId,
    // What iii runs first, then the programs of the project it only sees.
    roots: [...roots.filter((r) => !isOutside(r.activity)), ...roots.filter((r) => isOutside(r.activity))],
    rowCount: rows.length,
    finished: [...finished].sort((a, b) => (b.finished_at ?? 0) - (a.finished_at ?? 0)),
    totals: totalsOf(rows),
    running: rows.filter((a) => countsAsRunning(a, orphans)).length,
    needYou,
  }
}

/**
 * One group per project (what finished folds inside it; the schedules have their own lens), then "Other
 * work", then the workers. The projects follow the strip above them; without
 * it, the ones with something that needs you come first, then by CPU.
 */
export function workGroups(active: ActivitySummary[], completed: ActivitySummary[], projects: ProjectRow[], attention: AttentionItem[], order: readonly string[] = []): WorkGroups {
  const names = new Map(projects.map((p) => [p.id, p.name || p.id]))
  const needByProject = new Map<string, number>()
  const orphans = new Set(attention.filter((i) => i.kind === 'orphan').map((i) => i.activity_id ?? ''))
  let needNone = 0
  for (const item of attention) {
    if (!item.waits) continue
    if (item.project_id) needByProject.set(item.project_id, (needByProject.get(item.project_id) ?? 0) + 1)
    else needNone += 1
  }
  const workers = active.filter(isWorker)
  const buckets = new Map<string, { rows: ActivitySummary[]; done: ActivitySummary[] }>()
  const bucket = (key: string) => {
    let b = buckets.get(key)
    if (!b) buckets.set(key, (b = { rows: [], done: [] }))
    return b
  }
  for (const a of active) if (!isWorker(a) && !isScheduled(a) && !inOutsidePart(a)) bucket(a.project_id ?? '').rows.push(a)
  // A failure nobody looked at is stuck now, not history: it stays in the tree until it is restarted or dismissed.
  const unseen = new Set(attention.filter((i) => i.kind === 'failure').map((i) => i.activity_id))
  for (const a of completed) if (!isWorker(a) && !inOutsidePart(a)) bucket(a.project_id ?? '')[a.observed_state === 'failed' && unseen.has(a.id) ? 'rows' : 'done'].push(a)
  const groups: ProjectGroup[] = []
  let other: ProjectGroup | null = null
  for (const [key, b] of buckets) {
    if (key === '') other = groupOf('other', 'Other work', null, b.rows, b.done, needNone, orphans)
    else groups.push(groupOf(`project:${key}`, names.get(key) ?? key, key, b.rows, b.done, needByProject.get(key) ?? 0, orphans))
  }
  const place = (g: ProjectGroup) => {
    const at = order.indexOf(g.projectId ?? '')
    return at < 0 ? order.length : at
  }
  groups.sort((a, b) => place(a) - place(b) || b.needYou - a.needYou || b.totals.cpu - a.totals.cpu || a.title.localeCompare(b.title))
  return { projects: groups.filter((g) => g.rowCount + g.finished.length > 0), other, workers }
}

/** A large tree: projects with something that needs you open first; the rest fold to their header. */
export function startsOpen(group: ProjectGroup, index: number, total: number, forced: boolean): boolean {
  if (forced) return true
  if (total <= 4) return true
  return group.needYou > 0 || index < 2
}

// --- siblings and "n more" ---------------------------------------------------------------

export type Entry = { type: 'row'; node: TreeNode } | { type: 'group'; key: string; label: string; kind: RowKind; nodes: TreeNode[]; running: number; waiting: number }

export const GROUP_MIN = 3
export const FIRST_CHILDREN = 8

/** Siblings of the same kind and name with nothing under them group as "Step name × n". */
export function groupSiblings(nodes: TreeNode[], parent: ActivitySummary | null, expanded: ReadonlySet<string>, orphans?: ReadonlySet<string>): Entry[] {
  const counts = new Map<string, TreeNode[]>()
  const keyOf = (n: TreeNode) => `${rowKindOf(n.activity, parent)}:${rowTitle(n.activity, rowKindOf(n.activity, parent)).name}`
  for (const n of nodes) {
    if (n.children.length === 0) counts.set(keyOf(n), [...(counts.get(keyOf(n)) ?? []), n])
  }
  const out: Entry[] = []
  const done = new Set<string>()
  for (const n of nodes) {
    const key = keyOf(n)
    const group = counts.get(key)
    if (n.children.length === 0 && group && group.length >= GROUP_MIN && !expanded.has(`${parent?.id ?? 'root'}|${key}`)) {
      if (done.has(key)) continue
      done.add(key)
      out.push({
        type: 'group',
        key: `${parent?.id ?? 'root'}|${key}`,
        label: rowTitle(n.activity, rowKindOf(n.activity, parent)).name,
        kind: rowKindOf(n.activity, parent),
        nodes: group,
        running: group.filter((g) => countsAsRunning(g.activity, orphans)).length,
        waiting: group.filter((g) => g.activity.observed_state === 'waiting' || g.activity.attention_count > 0).length,
      })
    } else out.push({ type: 'row', node: n })
  }
  return out
}

interface Base {
  depth: number
  parent: ActivitySummary | null
  /** One per ancestor level: does its line continue past this row? */
  guides: ('line' | 'blank')[]
  last: boolean
}

export type FlatItem =
  | (Base & { type: 'row'; node: TreeNode; leaf: boolean })
  | (Base & { type: 'group'; entry: Extract<Entry, { type: 'group' }> })
  | (Base & { type: 'more'; parentId: string; count: number })

/**
 * The visible rows of a forest in order, with the lines the treegrid draws,
 * same-kind siblings grouped ("Step name × n") and a cap of first children
 * followed by "n more in this run".
 */
export function flattenRows(
  roots: TreeNode[],
  closed: ReadonlySet<string>,
  shownAll: ReadonlySet<string>,
  openGroups: ReadonlySet<string> = new Set(),
  cap = FIRST_CHILDREN,
  orphans?: ReadonlySet<string>,
): FlatItem[] {
  const out: FlatItem[] = []
  const walk = (list: TreeNode[], depth: number, parent: ActivitySummary | null, guides: ('line' | 'blank')[]) => {
    const capped = depth > 0 && !shownAll.has(parent?.id ?? '') && list.length > cap + 1
    const entries = groupSiblings(capped ? list.slice(0, cap) : list, parent, openGroups, orphans)
    entries.forEach((entry, i) => {
      const last = i === entries.length - 1 && !capped
      if (entry.type === 'group') {
        out.push({ type: 'group', entry, depth, parent, guides, last })
        return
      }
      const node = entry.node
      out.push({ type: 'row', node, depth, parent, guides, last, leaf: node.children.length === 0 })
      if (!closed.has(node.activity.id) && node.children.length > 0) walk(node.children, depth + 1, node.activity, [...guides, last ? 'blank' : 'line'])
    })
    if (capped && parent) out.push({ type: 'more', parentId: parent.id, count: list.length - cap, depth, parent, guides, last: true })
  }
  walk(roots, 0, null, [])
  return out
}

// --- the flat sorted view ------------------------------------------------------------------

export type SortKey = 'tree' | 'cpu' | 'memory' | 'newest' | 'name'

/** `label` is the menu, `chip` what the bar says on a phone, `title` how the list it makes is ordered. */
export const SORTS: { value: SortKey; label: string; chip: string; title: string }[] = [
  { value: 'tree', label: 'Tree: who started what', chip: '', title: '' },
  { value: 'cpu', label: 'CPU, highest first', chip: 'CPU', title: 'by CPU' },
  { value: 'memory', label: 'Memory, highest first', chip: 'Memory', title: 'by memory' },
  { value: 'newest', label: 'Newest first', chip: 'Newest', title: 'newest first' },
  { value: 'name', label: 'Name', chip: 'Name', title: 'by name' },
]

/** Ordered by use, only what was measured is in the list, workers too: any of them can be the heavy one. */
export function sortRows(rows: ActivitySummary[], key: SortKey, cpuOf: (a: ActivitySummary) => number | null = (a) => a.cpu_percent): ActivitySummary[] {
  const measured = (a: ActivitySummary) => (key === 'cpu' ? cpuOf(a) != null : key === 'memory' ? a.rss_bytes != null : !isWorker(a))
  const out = rows.filter((a) => measured(a) && !isScheduled(a))
  switch (key) {
    case 'cpu':
      return out.sort((a, b) => (cpuOf(b) ?? 0) - (cpuOf(a) ?? 0) || a.name.localeCompare(b.name))
    case 'memory':
      return out.sort((a, b) => (b.rss_bytes ?? -1) - (a.rss_bytes ?? -1) || a.name.localeCompare(b.name))
    case 'newest':
      return out.sort((a, b) => (b.started_at ?? 0) - (a.started_at ?? 0) || a.name.localeCompare(b.name))
    case 'name':
      return out.sort((a, b) => a.name.localeCompare(b.name))
    default:
      return out
  }
}

/** "Project A › Release › Step name" for the flat view, from `parent_id`. */
export function pathText(a: ActivitySummary, byId: ReadonlyMap<string, ActivitySummary>, projectName: string | null): string {
  const names: string[] = []
  let node: ActivitySummary | undefined = a.parent_id ? byId.get(a.parent_id) : undefined
  for (let i = 0; node && i < 16; i += 1) {
    names.unshift(isTicket(node.kind) ? ticketKey(node) : node.name || node.label)
    node = node.parent_id ? byId.get(node.parent_id) : undefined
  }
  return [projectName, ...names].filter(Boolean).join(' › ')
}

// --- heavy, orphans and needs you -------------------------------------------------------------

export interface Flags {
  /** activity id → what the control plane calls heavy. A budget or idle warning is not. */
  heavy: ReadonlyMap<string, Heavy>
  orphans: ReadonlySet<string>
  waits: ReadonlyMap<string, 'approval' | 'question'>
  terminalWaits: ReadonlySet<string>
}

export function flagsOf(attention: readonly AttentionItem[], byId: ReadonlyMap<string, ActivitySummary>, heavy: readonly Heavy[] = []): Flags {
  const orphans = new Set<string>()
  const waits = new Map<string, 'approval' | 'question'>()
  const terminalWaits = new Set<string>()
  for (const item of attention) {
    const id = item.activity_id
    if (!id) continue
    if (item.kind === 'orphan') orphans.add(id)
    else if (item.kind === 'approval' || item.kind === 'question') waits.set(id, item.kind)
    else if (item.kind === 'action_required' && (item.activity_kind === 'terminal.agent' || byId.get(id)?.kind === 'terminal.agent')) terminalWaits.add(id)
  }
  return { heavy: new Map(heavy.map((h) => [h.activity_id, h])), orphans, waits, terminalWaits }
}

/** The "n" of the bulk buttons: what the selector would touch. Approximate: the preview has the exact list. */
export function bulkCounts(active: readonly ActivitySummary[], flags: Flags, byId: ReadonlyMap<string, ActivitySummary>): { background: number; unused: number } {
  const background = active.filter((a) => {
    if (a.observed_state !== 'running' || a.management === 'observed') return false
    if (!a.capabilities.includes('pause')) return false
    if (a.kind.startsWith('agent') || isTicket(a.kind) || isTerminalAgent(a.kind)) return false
    const root = rootOf(a, byId)
    return originKey(root.started_from) !== 'you' && originKey(root.started_from) !== 'chat'
  }).length
  return { background, unused: flags.orphans.size }
}

// --- filters ------------------------------------------------------------------------------------

export interface Filters {
  search: string
  show: 'all' | 'messages' | 'schedules'
  project: string
  kind: KindFilter
  startedBy: 'all' | OriginKey
  sort: SortKey
  /** The Schedules lens keeps its own. */
  scheduleSort: ScheduleSort
}

export const NO_FILTERS: Filters = { search: '', show: 'all', project: 'all', kind: 'all', startedBy: 'all', sort: 'tree', scheduleSort: 'next' }

/** What the Filters menu holds; the project shows on its own chip. */
export function activeFilterCount(f: Filters): number {
  return (f.kind !== 'all' ? 1 : 0) + (f.startedBy !== 'all' ? 1 : 0)
}

export function searchMatches(a: ActivitySummary, query: string, projectName: string | null): boolean {
  const q = query.trim().toLowerCase()
  if (!q) return true
  return [a.label, a.name, projectName, a.ports?.map((p) => `:${p}`).join(' ')].some((t) => t != null && t.toLowerCase().includes(q))
}

export interface FilterContext {
  byId: ReadonlyMap<string, ActivitySummary>
  flags: Flags
  projectName: (id: string | null) => string | null
}

/** The rows that pass every filter, children following their root for Started by. */
export function filterActive(rows: ActivitySummary[], f: Filters, ctx: FilterContext): ActivitySummary[] {
  return rows.filter((a) => {
    if (f.project !== 'all' && a.project_id !== f.project) return false
    if (f.kind !== 'all' && rowKindOf(a, a.parent_id ? (ctx.byId.get(a.parent_id) ?? null) : null) !== f.kind) return false
    if (!matchesStartedBy(a, ctx.byId, f.startedBy)) return false
    if (f.show !== 'all') return false
    if (!searchMatches(a, f.search, ctx.projectName(a.project_id))) return false
    return true
  })
}

/**
 * The filters over what runs and what finished: a finished row that matches stays in its fold,
 * and a finished child follows its root for Started by, so the lookup holds both.
 */
export function filterWork(active: ActivitySummary[], completed: ActivitySummary[], f: Filters, ctx: FilterContext): { active: ActivitySummary[]; finished: ActivitySummary[] } {
  const byId = new Map([...ctx.byId, ...completed.map((a) => [a.id, a] as const)])
  const withAll = { ...ctx, byId }
  return { active: filterActive(active, f, withAll), finished: filterActive(completed, f, withAll) }
}

export function isFiltered(f: Filters): boolean {
  return f.search.trim() !== '' || f.project !== 'all' || f.kind !== 'all' || f.startedBy !== 'all' || f.show !== 'all'
}

/** The empty state of a filter that hides everything. */
export function noMatch(f: Filters, projectName: string | null): { title: string; description: string; action: string } {
  if (f.search.trim()) return { title: `Nothing matches “${f.search.trim()}”`, description: 'Search looks at names, commands, ports and projects.', action: 'Clear search' }
  if (f.show === 'messages') return { title: 'No message waits for you', description: 'Messages people send you on Slack, email, WhatsApp or Telegram show up here.', action: 'Show all work' }
  const plural = kindPlural(f.kind)
  const what = plural ? plural.toLowerCase() : 'work'
  return { title: `No ${what}${projectName ? ` in ${projectName}` : ''}`, description: 'Nothing matches these filters right now.', action: 'Clear filters' }
}

// --- the columns -----------------------------------------------------------------------------------

export type ColumnId = 'name' | 'where' | 'status' | 'by' | 'cpu' | 'mem' | 'age' | 'act'

export const COLUMN: Record<ColumnId, { label: string; width: string }> = {
  name: { label: 'Name', width: 'minmax(0, 1fr)' },
  where: { label: 'Where', width: '200px' },
  status: { label: 'Status', width: '210px' },
  by: { label: 'Started by', width: '150px' },
  cpu: { label: 'CPU', width: '130px' },
  mem: { label: 'Memory', width: '84px' },
  age: { label: 'Age', width: '60px' },
  act: { label: '', width: '92px' },
}

/** The columns a list draws: one with nothing in any of its rows is left out. `tight` is the tree beside a panel. */
export function columnsFor(rows: readonly ActivitySummary[], tight: boolean): ColumnId[] {
  const cpu = rows.some((a) => a.cpu_percent != null)
  if (tight) return ['name', 'status', ...(cpu ? (['cpu'] as const) : []), 'act']
  const mem = rows.some((a) => a.rss_bytes != null)
  return ['name', 'status', 'by', ...(cpu ? (['cpu'] as const) : []), ...(mem ? (['mem'] as const) : []), 'age', 'act']
}

/** The columns of the flat list: where each one runs, in place of its status and who started it. */
export function flatColumns(rows: readonly ActivitySummary[], tight: boolean): ColumnId[] {
  return columnsFor(rows, tight).flatMap((c): ColumnId[] => (c === 'status' ? ['where'] : c === 'by' ? [] : [c]))
}

/** The grid template of those columns; beside a panel the last one keeps only the menu. */
export function columnsTemplate(columns: readonly ColumnId[], tight: boolean): string {
  const flat = columns.includes('where')
  return columns.map((c) => (flat && c === 'cpu' && !tight ? '180px' : tight && c === 'act' ? '32px' : tight && (c === 'status' || c === 'where') ? '172px' : COLUMN[c].width)).join(' ')
}

export { ticketHasNoAgent }

/**
 * Rows that closed stay where they were until they leave (design W4): each one
 * goes back at the position it had in the list before it closed, never at the end.
 */
export function placeClosed<S, C extends { at: number }>(shown: readonly S[], closed: readonly C[]): ({ type: 'open'; value: S } | { type: 'closed'; value: C })[] {
  const out: ({ type: 'open'; value: S } | { type: 'closed'; value: C })[] = shown.map((value) => ({ type: 'open', value }))
  const byPlace = [...closed].sort((a, b) => a.at - b.at)
  byPlace.forEach((value, n) => out.splice(Math.min(value.at + n, out.length), 0, { type: 'closed', value }))
  return out
}
