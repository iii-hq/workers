/**
 * What the Resources, History and Policies views read beyond the shared
 * calls in `api.ts`, and the figures they draw from it (budget gauges, the
 * treemap's input, limits across machines). Pure functions where they can be.
 */

import { formatBytes } from '@iii-dev/console-ui/format'
import type { ExtensionIii } from '@iii-dev/console-ui'
import { fetchPolicies, fetchResourcesView, type ResourcesView } from './api'
import type { Cell, TimelineCommand, TreeInput } from './charts'
import { channelWord } from './company'
import { kindWord } from './model'
import type { ActivitySummary, HistoryEntry, HistoryPage, Lease, PoliciesResponse, PolicyConfig, ProjectUse, ResourcesSummary, UsagePoint } from './types'

// --- Resources ------------------------------------------------------------------

export interface ResourcesBoard {
  view: ResourcesView
  /** The CPU of each project over the same window, for the sparkline on its treemap cell. */
  projectSeries: Record<string, UsagePoint[]>
  /** The limits in force; null when the control plane would not say. */
  config: PolicyConfig | null
  fleet: Fleet
}

const PROJECT_SERIES_MAX = 6

export async function fetchResourcesBoard(iii: ExtensionIii): Promise<ResourcesBoard> {
  const [view, policies, federation] = await Promise.all([fetchResourcesView(iii), fetchPolicies(iii).catch(() => null), fetchFleet(iii)])
  const ids = view.summary.by_project.map((p) => p.project_id).slice(0, PROJECT_SERIES_MAX)
  const series = await Promise.all(
    ids.map((project_id) =>
      iii
        .call<{ series: UsagePoint[] }>('control-plane::resources::usage', { project_id, window: '30m' })
        .then((r) => r.series)
        .catch(() => [] as UsagePoint[]),
    ),
  )
  return { view, projectSeries: Object.fromEntries(ids.map((id, i) => [id, series[i]])), config: policies?.effective ?? null, fleet: fleetOf(federation, policies?.effective ?? null, Date.now()) }
}

export type Measure = 'cpu' | 'memory'

/** The treemap's input: projects of the top consumers, with an Infrastructure group for workers and a bucket for the rest. */
export function treeInput(summary: ResourcesSummary, measure: Measure): TreeInput[] {
  const value = (a: ActivitySummary) => (measure === 'cpu' ? (a.cpu_percent ?? 0) : (a.rss_bytes ?? 0))
  const groups = new Map<string, Cell[]>()
  for (const a of summary.top) {
    const key = a.project_id ?? (a.kind.startsWith('worker') ? '_infra' : '_machine')
    groups.set(key, [...(groups.get(key) ?? []), { key: a.id, value: value(a) }])
  }
  return [...groups.entries()].map(([key, children]) => ({ key, value: children.reduce((s, c) => s + c.value, 0), children }))
}

export function groupName(key: string, projectName: (id: string | null) => string): string {
  return key === '_infra' ? 'Infrastructure' : key === '_machine' ? 'Machine' : projectName(key)
}

/** True when there is something to size: at least one owner with a reading above zero. */
export function measurable(summary: ResourcesSummary, measure: Measure): boolean {
  return summary.top.some((a) => (measure === 'cpu' ? (a.cpu_percent ?? 0) : (a.rss_bytes ?? 0)) > 0)
}

export const PRESSURE_FRACTION: Record<string, number> = { normal: 0.2, warning: 0.66, critical: 1 }

// --- budgets --------------------------------------------------------------------

export interface BudgetGauge {
  key: string
  label: string
  /** What the label counts, under the name. */
  sub: string
  value: number
  limit: number
  unit: 'usd' | 'count' | 'bytes'
}

const ACTIVE_STATES = new Set(['pending', 'starting', 'running', 'waiting', 'paused'])

const MACHINE_COST = 'machine-cost'

/** Every budget that has a limit, with how much of it is used right now. */
export function budgetGauges(config: PolicyConfig, projects: ProjectUse[], active: ActivitySummary[], leases: Lease[], name: (id: string) => string, costToday: number | null): BudgetGauge[] {
  const out: BudgetGauge[] = []
  const daily = config.budgets.machine.daily_cost_usd
  if (daily != null) out.push({ key: MACHINE_COST, label: 'This machine', sub: 'cost today', value: costToday ?? 0, limit: daily, unit: 'usd' })
  const running = active.filter((a) => ACTIVE_STATES.has(a.observed_state))
  for (const [cls, limit] of Object.entries(config.budgets.machine.max_concurrent ?? {})) {
    if (limit == null) continue
    // A class is counted where the machine admits work: its leases.
    const used = leases.filter((l) => l.class === cls && !(l.state === 'waiting' || l.state === 'queued' || (l.position ?? 0) > 0)).length
    out.push({ key: `class-${cls}`, label: cls.charAt(0).toUpperCase() + cls.slice(1).replace(/_/g, ' '), sub: 'at once', value: used, limit, unit: 'count' })
  }
  for (const [id, b] of Object.entries(config.budgets.projects)) {
    const use = projects.find((p) => p.project_id === id)
    if (b.daily_cost_usd != null) out.push({ key: `${id}-cost`, label: name(id), sub: 'cost today', value: use?.cost_today_usd ?? 0, limit: b.daily_cost_usd, unit: 'usd' })
    if (b.max_concurrent_agents != null)
      out.push({ key: `${id}-agents`, label: name(id), sub: 'agents at once', value: running.filter((a) => a.project_id === id && a.kind.startsWith('agent')).length, limit: b.max_concurrent_agents, unit: 'count' })
    if (b.max_memory_bytes != null) out.push({ key: `${id}-mem`, label: name(id), sub: 'memory', value: use?.rss_bytes ?? 0, limit: b.max_memory_bytes, unit: 'bytes' })
  }
  return out
}

/** Limits that have no total to fill (memory kept free, a longest run, an idle time, a cost for one activity): words, not gauges. */
export function plainLimits(config: PolicyConfig): { key: string; label: string; value: string }[] {
  const out: { key: string; label: string; value: string }[] = []
  const keep = config.budgets.machine.reserve_memory_bytes
  if (keep) out.push({ key: 'keep', label: 'Memory kept free', value: formatBytes(keep) })
  for (const [kind, b] of Object.entries(config.budgets.kinds)) {
    const each = `Each ${kindWord(kind).toLowerCase()}`
    if (b.max_cost_usd != null) out.push({ key: `${kind}-cost`, label: each, value: `$${b.max_cost_usd.toFixed(2)}` })
    if (b.max_duration_s != null) out.push({ key: `${kind}-dur`, label: `${each} · longest run`, value: `${Math.round(b.max_duration_s / 60)} min` })
    if (b.idle_timeout_s != null) out.push({ key: `${kind}-idle`, label: `${each} · idle for`, value: `${Math.round(b.idle_timeout_s / 60)} min` })
  }
  return out
}

// --- limits across machines -----------------------------------------------------

export interface FleetBudget {
  scope: string
  kind: string
  limit: number
  used_elsewhere: number
}

export interface Fleet {
  on: boolean
  at: number | null
  stale: boolean
  budgets: FleetBudget[]
}

const DEFAULT_STALE_S = 900

const fetchFleet = (iii: ExtensionIii) => iii.call<{ fleet_budgets?: boolean; fleet_allowance?: unknown }>('control-plane::federation::get', {}).catch(() => null)

/** What iii cloud last said about the limits across machines, and whether it is still good. */
export function fleetOf(federation: { fleet_budgets?: boolean; fleet_allowance?: unknown } | null, config: PolicyConfig | null, now: number): Fleet {
  if (!federation?.fleet_budgets) return { on: false, at: null, stale: false, budgets: [] }
  const allowance = (federation.fleet_allowance ?? null) as { at?: unknown; budgets?: unknown } | null
  const budgets = Array.isArray(allowance?.budgets)
    ? (allowance.budgets as FleetBudget[]).filter((b) => typeof b.limit === 'number' && typeof b.used_elsewhere === 'number')
    : []
  const at = typeof allowance?.at === 'number' ? allowance.at : null
  const staleS = (config as { federation?: { fleet_budgets_stale_s?: number } } | null)?.federation?.fleet_budgets_stale_s ?? DEFAULT_STALE_S
  return { on: true, at, stale: allowance == null || (at != null && now - at > staleS * 1000), budgets }
}

/** What the Budgets say when this machine has no budget of its own: the ones across machines may still hold it (D-135). */
export function noLimitsWords(fleet: Fleet): { title: string; description: string } {
  if (fleet.budgets.length === 0) return { title: 'No budget is set', description: 'Agents start work as soon as they ask.' }
  const title = 'This machine has no budget of its own'
  return { title, description: fleet.stale ? 'Agents start work as soon as they ask.' : 'The budgets across my machines still count. They change in iii cloud.' }
}

export interface NestedBudget {
  key: string
  label: string
  sub: string
  /** This machine's use. */
  here: number
  /** All machines together. */
  all: number
  /** The limit across machines. */
  fleetLimit: number
  /** This machine's own limit, when it has one. */
  ownLimit: number | null
  unit: 'usd' | 'count'
}

/** The limits across machines as nested gauges: this machine's part inside the whole. */
export function nestedBudgets(fleet: Fleet, gauges: BudgetGauge[], projects: ProjectUse[], active: ActivitySummary[], name: (id: string) => string, costToday: number | null): NestedBudget[] {
  const agents = active.filter((a) => ACTIVE_STATES.has(a.observed_state) && a.kind.startsWith('agent')).length
  return fleet.budgets.map((b, i) => {
    const byName = projects.find((p) => name(p.project_id) === b.scope)
    const cost = b.kind === 'daily_cost_usd'
    const here = cost ? (b.scope === '*' ? (costToday ?? 0) : (byName?.cost_today_usd ?? 0)) : b.scope === '*' ? agents : active.filter((a) => a.project_id === byName?.project_id && a.kind.startsWith('agent') && ACTIVE_STATES.has(a.observed_state)).length
    // The limit of the whole machine is its own; one of a project never stands for it.
    const own = b.scope === '*' ? gauges.find((g) => cost && g.key === MACHINE_COST) : gauges.find((g) => (cost ? g.unit === 'usd' : g.unit === 'count' && g.sub === 'agents at once') && g.label === b.scope)
    return {
      key: `${b.scope}-${b.kind}-${i}`,
      label: b.scope === '*' ? (cost ? 'Agent cost today' : 'Agents at once') : b.scope,
      sub: b.scope === '*' ? 'all my machines' : cost ? 'cost today' : 'agents at once',
      here,
      all: here + b.used_elsewhere,
      fleetLimit: b.limit,
      ownLimit: own?.limit ?? null,
      unit: cost ? 'usd' : 'count',
    }
  })
}

// --- History --------------------------------------------------------------------

export interface HistoryBoard {
  page: HistoryPage
  commands: TimelineCommand[]
  /** Every activity the page can place: the running ones and the recent finished ones. */
  activities: ActivitySummary[]
}

const HISTORY_LIMIT = 200

interface CommandJson {
  command_id: string
  origin?: string | null
  authority?: { actor?: { id?: string | null; person?: string | null } | null } | null
  action?: string | null
  status?: string | null
  target?: { activity_id?: string; project_id?: string; root_id?: string; id?: string; closed?: { who: string }[] } | null
  preview?: { counts?: { will_apply?: number; stops_with?: number; kept_shared?: number; skipped?: number } } | null
  created_at?: number | null
}

const NAMED = 3

/** The person's Disconnect, and who waited for their answer there: those requests closed, and nobody refused them. */
function disconnected({ id, closed = [] }: { id?: string; closed?: { who: string }[] }): Pick<TimelineCommand, 'word' | 'detail'> {
  const names = closed.slice(0, NAMED).map((c) => c.who)
  if (closed.length > NAMED) names.push(`${closed.length - NAMED} more`)
  const who = names.length > 1 ? `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}` : names[0]
  return { word: `Disconnected ${channelWord(id ?? 'a channel')}`, detail: who ? `${who} ${closed.length > 1 ? 'were' : 'was'} waiting for your answer. ${closed.length > 1 ? 'Those requests' : 'That request'} closed with it.` : null }
}

export function commandOf(c: CommandJson): TimelineCommand | null {
  if (c.created_at == null) return null
  const counts = c.preview?.counts
  return {
    id: c.command_id,
    at: c.created_at,
    action: c.action ?? 'command',
    ...(c.action === 'channel.disconnect' && disconnected(c.target ?? {})),
    origin: c.origin ?? 'local',
    channel: c.origin === 'channel' ? c.authority?.actor?.id : null,
    person: c.origin === 'channel' ? c.authority?.actor?.person : null,
    status: c.status ?? 'working',
    activity_id: c.target?.activity_id ?? c.target?.root_id ?? null,
    project_id: c.target?.project_id ?? null,
    counts: counts ? { stopped: (counts.will_apply ?? 0) + (counts.stops_with ?? 0), kept: counts.kept_shared ?? 0, skipped: counts.skipped ?? 0 } : null,
  }
}

export async function fetchHistoryBoard(iii: ExtensionIii, types: string[] | null): Promise<HistoryBoard> {
  // Commands come from their own audit, so a filter that asks only for commands needs no history page.
  const wanted = types ? types.filter((t) => t !== 'command') : undefined
  const [page, commands, active, finished] = await Promise.all([
    wanted && wanted.length === 0
      ? Promise.resolve<HistoryPage>({ entries: [], cursor: null })
      : iii.call<HistoryPage>('control-plane::activities::history', { types: wanted, limit: HISTORY_LIMIT }),
    iii.call<{ commands: CommandJson[] }>('control-plane::commands::list', { limit: 100 }).catch(() => null),
    iii.call<{ activities: ActivitySummary[] }>('control-plane::activities::list', { filter: { state: 'active' }, limit: 500 }).catch(() => null),
    iii.call<{ activities: ActivitySummary[] }>('control-plane::activities::list', { filter: { state: 'terminal' }, order: 'recent', limit: 100 }).catch(() => null),
  ])
  const seen = new Set<string>()
  const activities = [...(active?.activities ?? []), ...(finished?.activities ?? [])].filter((a) => !seen.has(a.id) && seen.add(a.id))
  return {
    page,
    commands: (commands?.commands ?? []).map(commandOf).filter((c): c is TimelineCommand => c != null),
    activities,
  }
}

/** The kinds a person can filter on; the first shows everything. */
export const KIND_FILTERS = [
  { value: 'all', label: 'All', types: null as string[] | null, commands: true, events: true },
  { value: 'commands', label: 'Commands', types: ['command'], commands: true, events: false },
  { value: 'state', label: 'State changes', types: ['state', 'health'], commands: false, events: true },
  { value: 'attention', label: 'Asked you', types: ['attention'], commands: false, events: true },
] as const
export type KindFilter = (typeof KIND_FILTERS)[number]['value']

export const ORIGINS = [
  { value: 'any', label: 'Anyone' },
  { value: 'local', label: 'You' },
  { value: 'agent', label: 'An agent' },
  { value: 'cloud', label: 'iii cloud' },
] as const
export type OriginFilter = (typeof ORIGINS)[number]['value']

/** Who did a command, and from where: the same words as what was resolved in Attention. */
export function byWord({ origin, channel, person }: Pick<TimelineCommand, 'origin' | 'channel' | 'person'>): string {
  if (origin === 'cloud') return 'by you · iii cloud'
  if (origin === 'channel') {
    const place = channel ? channelWord(channel) : 'the channel'
    return person ? `by ${person} · ${place}` : `in ${place}`
  }
  return `by ${origin === 'local' ? 'you' : origin === 'agent' ? 'an agent' : origin === 'policy' ? 'a policy' : origin}`
}

export interface HistoryFilters {
  project: string | 'all'
  kind: KindFilter
  origin: OriginFilter
}

/** Which commands and events the filters leave on the timeline. */
export function applyFilters(
  commands: TimelineCommand[],
  entries: HistoryEntry[],
  activities: ActivitySummary[],
  f: HistoryFilters,
): { commands: TimelineCommand[]; entries: HistoryEntry[] } {
  const kind = KIND_FILTERS.find((k) => k.value === f.kind) ?? KIND_FILTERS[0]
  const projectOf = new Map(activities.map((a) => [a.id, a.project_id]))
  const inProject = (id: string | null, project: string | null) => f.project === 'all' || (id ? projectOf.get(id) : project) === f.project
  return {
    // History entries carry no origin: asking for one person's or one agent's work leaves commands only.
    commands: kind.commands ? commands.filter((c) => (f.origin === 'any' || c.origin === f.origin) && inProject(c.activity_id, c.project_id)) : [],
    entries: kind.events && f.origin === 'any' ? entries.filter((e) => inProject(e.activity_id, null)) : [],
  }
}

// --- Policies -------------------------------------------------------------------

export interface PoliciesBoard {
  policies: PoliciesResponse
  summary: ResourcesSummary | null
  active: ActivitySummary[]
  leases: Lease[]
  fleet: Fleet
}

export async function fetchPoliciesBoard(iii: ExtensionIii): Promise<PoliciesBoard> {
  const [policies, summary, active, federation, leases] = await Promise.all([
    fetchPolicies(iii),
    iii.call<ResourcesSummary>('control-plane::resources::summary', {}).catch(() => null),
    iii.call<{ activities: ActivitySummary[] }>('control-plane::activities::list', { filter: { state: 'active' }, limit: 500 }).catch(() => null),
    fetchFleet(iii),
    iii.call<{ leases: Lease[] }>('control-plane::resources::reservations', {}).catch(() => null),
  ])
  return { policies, summary, active: active?.activities ?? [], leases: leases?.leases ?? [], fleet: fleetOf(federation, policies.effective, Date.now()) }
}
