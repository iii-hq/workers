import type { Host } from '@iii-dev/console-ui'
import { Badge, EmptyState, Select, SegmentedControl, Skeleton, StatusPanel, WorkerConfigurationDialog } from '@iii-dev/console-ui'
import { formatBytes, formatRelative } from '@iii-dev/console-ui/format'
import { Activity, ArrowRight, Check, Minus, RefreshCw, Settings } from '@iii-workers/icons'
import { useCallback, useMemo, useState } from 'react'
import { fetchHistoryPage, fetchResolved, LIVE_EVENTS, SAMPLE_EVENTS } from './api'
import {
  applyFilters,
  type BudgetGauge,
  budgetGauges,
  fetchHistoryBoard,
  fetchPoliciesBoard,
  fetchResourcesBoard,
  groupName,
  type HistoryFilters,
  KIND_FILTERS,
  type KindFilter,
  kindLimits,
  type Measure,
  measurable,
  nestedBudgets,
  noLimitsWords,
  ORIGINS,
  type OriginFilter,
  PRESSURE_FRACTION,
  treeInput,
} from './board-data'
import { askLine } from './approval'
import { questionText } from './company'
import { buildTimeline, type LaneBy } from './charts'
import { ArcGauge, GuaranteeMarks, type Mark, NestedGauge, PortGraph, QueueTokens, queueLanes, Treemap, Trend } from './drawings'
import { coresText, machineCores } from './cores'
import { Button } from './held'
import { useRead } from './live'
import { useIsPhone } from './media'
import { actionWord, attentionKindWord, glyphOf, kindWord } from './model'
import { endedRow } from './model-work'
import { resultText } from './model-messages'
import { severalOf } from './questions'
import { useInPlace } from './still'
import { MarkerCard, TimelineChart } from './timeline'
import type { ActivitySummary, AttentionItem, Capabilities, HistoryEntry, ProjectRow } from './types'

function Retry({ onClick }: { onClick: () => void }) {
  return (
    <Button size="sm" variant="secondary" onClick={onClick}>
      <RefreshCw size={16} />
      Retry
    </Button>
  )
}

function Loading({ rows = 3 }: { rows?: number }) {
  return (
    <div className="cp-ui-col" aria-busy="true">
      {Array.from({ length: rows }, (_, i) => (
        <Skeleton key={i} className="cp-ui-sk is-tile" />
      ))}
    </div>
  )
}

function Failed({ headline, message, onRetry }: { headline: string; message: string; onRetry: () => void }) {
  return <StatusPanel variant="alert" role="alert" headline={headline} detail={`${message} Your work keeps running.`} action={<Retry onClick={onRetry} />} />
}

/** This worker's settings, where its limits are (D-135). The Console opens them, so the button works wherever the page is. */
function useSettings(configurationId: string) {
  const [open, setOpen] = useState(false)
  return { edit: () => setOpen(true), settings: <WorkerConfigurationDialog configurationId={open ? configurationId : null} onClose={() => setOpen(false)} /> }
}

const nameOf = (id: string | null, known: Map<string, ActivitySummary>) => (id ? (known.get(id)?.name ?? id.split(':').pop() ?? id) : 'Machine')

// --- Attention: recently resolved -------------------------------------------------

/** What was resolved, the result and who answered. `activities` name the channel a message came from. */
export function RecentlyResolved({ host, activities }: { host: Host; activities: readonly ActivitySummary[] }) {
  const read = useCallback(() => fetchResolved(host.iii), [host])
  const live = useRead<AttentionItem[]>(host, 'resolved', read, LIVE_EVENTS)
  const items = live.data ?? []
  if (items.length === 0) return null
  return (
    <section className="cp-ui-col" aria-label="Recently resolved">
      <span className="cp-ui-meta">Recently resolved</span>
      <div className="cp-ui-tokens">
        {items.map((item) => (
          <span key={item.id} className="cp-ui-token">
            <Check size={16} />
            <span>
              <b>{askLine(item) ?? (severalOf(item) ? questionText(item) : item.title) ?? attentionKindWord(item.kind)}</b>{' '}
              <span className="cp-ui-faint">
                {resultText(item, activities)}
                {item.resolved_at ? ` · ${formatRelative(item.resolved_at)}` : ''}
              </span>
            </span>
          </span>
        ))}
      </div>
    </section>
  )
}

// --- shared: the three marks and the budget gauges ----------------------------------

const MARK = (v: unknown): Mark => (v === true || v === 'full' ? 'yes' : v === false || v === 'none' || v == null ? 'no' : 'partial')

/** The three things the machine can guarantee, from what the system worker can do. */
function guaranteeRows(c: Capabilities): { label: string; mark: Mark; hint: string }[] {
  const both = (a: unknown, b: unknown): Mark => (a === true && b === true ? 'yes' : a === true || b === true ? 'partial' : 'no')
  return [
    { label: 'Monitoring', mark: both(c.cpu_monitoring, c.memory_monitoring), hint: 'Reads CPU and memory' },
    { label: 'Hard limits', mark: both(c.cpu_hard_limit, c.memory_hard_limit), hint: 'Keeps one activity within a share' },
    { label: 'Process grouping', mark: MARK(c.process_grouping), hint: 'Stops a whole tree together' },
  ]
}

const usd = (n: number) => `$${n.toFixed(2)}`

function gaugeText(g: BudgetGauge): { text: string; sub: string } {
  if (g.unit === 'usd') return { text: usd(g.value), sub: `of ${usd(g.limit)}` }
  if (g.unit === 'bytes') return { text: formatBytes(g.value), sub: `of ${formatBytes(g.limit)}` }
  return { text: String(g.value), sub: `of ${g.limit}` }
}

function BudgetGauges({ gauges }: { gauges: BudgetGauge[] }) {
  return (
    <div className="cp-ui-gs">
      {gauges.map((g) => {
        const t = gaugeText(g)
        return <ArcGauge key={g.key} value={g.value} limit={g.limit} text={t.text} label={`${g.label} · ${g.sub}`} sub={t.sub} />
      })}
    </div>
  )
}

// --- Resources --------------------------------------------------------------------

const ResourcesLoading = () => (
  <div className="cp-ui-col" aria-busy="true">
    <div className="cp-ui-gs">
      {[0, 1, 2].map((i) => (
        <Skeleton key={i} className="cp-ui-sk is-gauge" />
      ))}
    </div>
    <Skeleton className="cp-ui-sk is-tree" />
  </div>
)

export function ResourcesView({ host, configurationId, active, projects, onOpen, onStop }: { host: Host; configurationId: string; active: ActivitySummary[]; projects: ProjectRow[]; onOpen: (id: string) => void; onStop: (a: ActivitySummary) => void }) {
  const read = useCallback(() => fetchResourcesBoard(host.iii), [host])
  const live = useRead(host, 'resources-board', read, SAMPLE_EVENTS)
  const [measure, setMeasure] = useState<Measure>('cpu')
  const known = useMemo(() => new Map(active.map((a) => [a.id, a])), [active])
  const names = useMemo(() => new Map(projects.map((p) => [p.id, p.name || p.id])), [projects])
  const { edit, settings } = useSettings(configurationId)
  const used = (a: ActivitySummary) => (measure === 'cpu' ? (a.cpu_percent ?? 0) : (a.rss_bytes ?? 0))
  const top = live.data?.view.summary.top ?? []
  const rows = useInPlace([...top].sort((a, b) => used(b) - used(a)).slice(0, 5), {
    id: (a) => a.id,
    left: (a) => top.find((t) => t.id === a.id) ?? known.get(a.id) ?? endedRow(a),
    asked: `${measure} ${live.data != null}`,
  })
  if (live.loading) return <ResourcesLoading />
  if (live.error && !live.data) return <Failed headline="Couldn't read resources" message={live.error} onRetry={live.refresh} />
  if (!live.data) return null
  const { view, projectSeries, config, fleet } = live.data
  const { summary, cpu, leases } = view
  const m = summary.machine
  const cores = machineCores(m?.cpu_percent, m?.cpu_count)
  const projectName = (id: string | null) => (id ? (names.get(id) ?? id) : 'Machine')
  const groupLabel = (key: string) => groupName(key, projectName)
  const owners = new Map(summary.top.map((a) => [a.id, a]))
  const tree = treeInput(summary, measure)
  const gauges = config ? budgetGauges(config, summary.by_project, active, leases, (id) => projectName(id)) : []
  const pressured = m?.pressure === 'warning' || m?.pressure === 'critical'
  const memFraction = m?.memory_used != null && m.memory_total ? m.memory_used / m.memory_total : null
  const lanes = queueLanes(leases, config?.budgets.machine.max_concurrent ?? {})
  const ports = summary.ports.map((p) => ({ port: p.port, owner: p.activity_id, id: p.activity_id }))
  const maxUsed = Math.max(1e-9, ...summary.top.map(used))
  return (
    <div className="cp-ui-col">
      {m == null ? (
        <StatusPanel variant="info" headline="Resource numbers need the system worker" detail="Without it the control plane can still list what runs, but not how much it uses." />
      ) : (
        pressured && <StatusPanel variant={m.pressure === 'critical' ? 'alert' : 'warn'} headline="Under pressure" detail="New work waits its turn." />
      )}
      <div className="cp-ui-two">
        <section className="cp-ui-pnl" aria-label="This machine">
          <div className="cp-ui-pnl-h">
            <span className="cp-ui-pnl-t">This machine</span>
          </div>
          <div className="cp-ui-pnl-b">
            {m == null ? (
              <p className="cp-ui-meta">Not measured.</p>
            ) : (
              <div className="cp-ui-gs">
                <div className="cp-ui-gcol">
                  <ArcGauge value={m.cpu_percent} limit={100} text={cores != null ? cores.toFixed(1) : '—'} label="CPU" sub={m.cpu_count ? `of ${m.cpu_count} cores` : undefined} mark={false} />
                  <Trend values={cpu.map((p) => p.cpu_percent ?? 0)} max={100} label="CPU over the last half hour" />
                </div>
                <div className="cp-ui-gcol">
                  <ArcGauge value={memFraction} limit={1} text={m.memory_used != null ? formatBytes(m.memory_used) : '—'} label="Memory" sub={m.memory_total ? `of ${formatBytes(m.memory_total)}` : undefined} mark={false} fill={pressured ? 'warn' : undefined} />
                  <Trend values={cpu.map((p) => p.rss_bytes ?? 0)} max={m.memory_total ?? undefined} label="Memory over the last half hour" />
                </div>
                <div className="cp-ui-gcol">
                  <ArcGauge
                    value={PRESSURE_FRACTION[m.pressure ?? ''] ?? null}
                    limit={1}
                    text={m.pressure ? m.pressure.charAt(0).toUpperCase() + m.pressure.slice(1) : '—'}
                    label="Pressure"
                    sub="CPU and memory"
                    mark={false}
                    fill={m.pressure === 'critical' ? 'alert' : m.pressure === 'warning' ? 'warn' : 'ok'}
                  />
                </div>
              </div>
            )}
          </div>
        </section>
        <section className="cp-ui-pnl" aria-label="Budgets">
          <div className="cp-ui-pnl-h">
            <span className="cp-ui-pnl-t">Budgets</span>
            <Button className="cp-ui-sp" size="sm" variant="ghost" onClick={edit}>
              Change
            </Button>
            {settings}
          </div>
          <div className="cp-ui-pnl-b">
            {gauges.length === 0 ? <p className="cp-ui-meta">{Object.values(noLimitsWords(fleet)).join('. ')}</p> : <BudgetGauges gauges={gauges} />}
          </div>
        </section>
      </div>
      <section className="cp-ui-pnl" aria-label="Who is using it">
        <div className="cp-ui-pnl-h">
          <span className="cp-ui-pnl-t">Who is using it</span>
          <SegmentedControl<Measure> className="cp-ui-sp" aria-label="Measure" variant="tabs" value={measure} onChange={setMeasure} options={[{ value: 'cpu', label: 'CPU', icon: false }, { value: 'memory', label: 'Memory', icon: false }]} />
        </div>
        <div className="cp-ui-pnl-b">
          {summary.top.length === 0 || !measurable(summary, measure) ? (
            <EmptyState icon={Activity} title="Nothing is using measurable resources" description={m == null ? 'Install the system worker to see who uses the machine.' : 'Activity that works will show here, sized by its share.'} compact />
          ) : (
            <Treemap
              input={tree}
              owners={owners}
              names={groupLabel}
              series={(key) => {
                const points = projectSeries[key] ?? []
                if (points.length < 2) return null
                return <Trend values={points.map((p) => (measure === 'cpu' ? (p.cpu_percent ?? 0) : (p.rss_bytes ?? 0)))} label={`${groupLabel(key)} over the last half hour`} height={14} />
              }}
              measure={measure}
              onOpen={onOpen}
              describe={(a) => `${a.name}: ${a.cpu_percent != null ? `${coresText(a.cpu_percent / 100)} of CPU` : 'no CPU reading'}, ${a.rss_bytes != null ? formatBytes(a.rss_bytes) : 'no memory reading'}. Open.`}
            />
          )}
          {rows.map((a) => (
            <div key={a.id} className="cp-ui-use">
              <button type="button" className="cp-ui-trmain" onClick={() => onOpen(a.id)}>
                <span className="cp-ui-lb">{a.label}</span>
                <span className="cp-ui-nm">{a.name}</span>
              </button>
              <span className="cp-ui-bar-track" aria-hidden="true">
                <i style={{ width: `${used(a) > 0 ? Math.max(2, Math.round((used(a) / maxUsed) * 100)) : 0}%` }} />
              </span>
              <span className="cp-ui-meta">
                {a.cpu_percent != null ? `${coresText(a.cpu_percent / 100)} · ` : ''}
                {a.rss_bytes != null ? formatBytes(a.rss_bytes) : '—'}
              </span>
              {a.capabilities.includes('stop') && (
                <Button acts size="sm" variant="ghost" onClick={() => onStop(a)}>
                  {actionWord('stop')}
                </Button>
              )}
            </div>
          ))}
        </div>
      </section>
      <div className="cp-ui-two">
        <section className="cp-ui-pnl" aria-label="Ports">
          <div className="cp-ui-pnl-h">
            <span className="cp-ui-pnl-t">Ports</span>
            <span className="cp-ui-meta">{summary.ports.length} listening</span>
          </div>
          <div className="cp-ui-pnl-b">
            {ports.length === 0 ? (
              <p className="cp-ui-meta">Nothing is listening.</p>
            ) : (
              <PortGraph ports={ports} name={(id) => nameOf(id, known)} glyph={(id) => glyphOf(id ? (known.get(id)?.kind ?? '') : '')} onOpen={onOpen} />
            )}
          </div>
        </section>
        <section className="cp-ui-pnl" aria-label="Waiting to start">
          <div className="cp-ui-pnl-h">
            <span className="cp-ui-pnl-t">Waiting to start</span>
            {leases.length > 0 && <Badge variant="default">{lanes.reduce((n, l) => n + l.waiting.length, 0)}</Badge>}
          </div>
          <div className="cp-ui-pnl-b">{lanes.length === 0 ? <p className="cp-ui-meta">Nothing waits to start.</p> : <QueueTokens lanes={lanes} />}</div>
        </section>
      </div>
      <section className="cp-ui-pnl" aria-label="What this machine can guarantee">
        <div className="cp-ui-pnl-h">
          <span className="cp-ui-pnl-t">What this machine can guarantee</span>
        </div>
        <div className="cp-ui-pnl-b">
          <GuaranteeMarks rows={guaranteeRows(summary.capabilities)} />
        </div>
      </section>
    </div>
  )
}

// --- History ----------------------------------------------------------------------

export function HistoryView({ host, projects, onOpen, filters, onFilters }: {
  host: Host
  projects: ProjectRow[]
  onOpen: (id: string) => void
  filters: HistoryFilters
  onFilters: (f: HistoryFilters) => void
}) {
  const phone = useIsPhone()
  const kind = KIND_FILTERS.find((k) => k.value === filters.kind) ?? KIND_FILTERS[0]
  const types = kind.types ? [...kind.types] : null
  const read = useCallback(() => fetchHistoryBoard(host.iii, types), [host, filters.kind]) // eslint-disable-line react-hooks/exhaustive-deps
  const live = useRead(host, `history-${filters.kind}`, read, LIVE_EVENTS)
  const [lanes, setLanes] = useState<LaneBy>('project')
  const [at, setAt] = useState(1)
  const [selected, setSelected] = useState<string | null>(null)
  const [more, setMore] = useState<HistoryEntry[]>([])
  const [cursor, setCursor] = useState<string | null | undefined>(undefined)
  const [busy, setBusy] = useState(false)
  const names = useMemo(() => new Map(projects.map((p) => [p.id, p.name || p.id])), [projects])
  const set = (patch: Partial<HistoryFilters>) => {
    setMore([])
    setCursor(undefined)
    setSelected(null)
    onFilters({ ...filters, ...patch })
  }
  const board = live.data
  const filtered = useMemo(
    () => (board ? applyFilters(board.commands, [...board.page.entries, ...more], board.activities, filters) : null),
    [board, more, filters],
  )
  const timeline = useMemo(
    () =>
      board && filtered
        ? buildTimeline({
            activities: filtered.entries.length === 0 && filtered.commands.length > 0 ? [] : board.activities.filter((a) => filters.project === 'all' || a.project_id === filters.project),
            history: filtered.entries,
            commands: filtered.commands,
            now: Date.now(),
            by: lanes,
            projectName: (id) => (id ? (names.get(id) ?? id) : 'Machine'),
          })
        : null,
    // The window ends at the moment the data arrived, not at every render.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [board, filtered, lanes, names, filters.project],
  )
  const next = cursor === undefined ? (board?.page.cursor ?? null) : cursor
  const loadMore = async () => {
    if (!next) return
    setBusy(true)
    try {
      const page = await fetchHistoryPage(host.iii, types ? types.filter((t) => t !== 'command') : null, next)
      setMore((m) => [...m, ...page.entries])
      setCursor(page.cursor)
    } finally {
      setBusy(false)
    }
  }
  const clear = () => set({ project: 'all', kind: 'all', origin: 'any' })
  const anyFilter = filters.project !== 'all' || filters.kind !== 'all' || filters.origin !== 'any'
  const markers = timeline?.lanes.flatMap((l) => l.rows.flatMap((r) => r.markers)) ?? []
  const chosen = markers.find((m) => m.id === selected) ?? null
  const known = new Map((board?.activities ?? []).map((a) => [a.id, a]))
  const empty = timeline != null && timeline.lanes.length === 0
  let body: React.ReactNode
  if (live.loading) body = <Skeleton className="cp-ui-sk is-tree" aria-busy="true" />
  else if (live.error && !board) body = <Failed headline="Couldn't load the history" message={live.error} onRetry={live.refresh} />
  else if (empty && !anyFilter) body = <EmptyState icon={Activity} title="No history yet" description="Changes to what runs on this machine are kept here." compact />
  else if (empty) body = <EmptyState icon={Activity} title="Nothing matches these filters" description="Try another project, kind or person." action={{ label: 'Clear filters', onClick: clear }} compact />
  else if (timeline)
    body = (
      <>
        <TimelineChart timeline={timeline} at={at} onAt={setAt} selected={selected} onSelect={setSelected} onOpen={onOpen} label={`Timeline of this machine: a lane per ${lanes}, activities as bars, events as markers`} />
        {chosen && <MarkerCard marker={chosen} activity={chosen.activity_id ? (known.get(chosen.activity_id) ?? null) : null} onClose={() => setSelected(null)} onOpen={onOpen} />}
        {next && (
          <Button variant="secondary" size="sm" disabled={busy} onClick={loadMore}>
            Show older
          </Button>
        )}
      </>
    )
  return (
    <div className="cp-ui-col">
      <div className="cp-ui-hrow cp-ui-filters" role="group" aria-label="Filters">
        <Select<string> aria-label="Project" value={filters.project} onChange={(project) => set({ project })} options={[{ value: 'all', label: 'All projects' }, ...projects.map((p) => ({ value: p.id, label: p.name || p.id }))]} />
        <Select<KindFilter> aria-label="Kind" value={filters.kind} onChange={(kind) => set({ kind })} options={KIND_FILTERS.map((k) => ({ value: k.value, label: k.label }))} />
        {phone ? (
          <Select<OriginFilter> aria-label="Who" value={filters.origin} onChange={(origin) => set({ origin })} options={ORIGINS.map((o) => ({ value: o.value, label: o.value === 'any' ? 'Anyone' : o.label }))} />
        ) : (
          <SegmentedControl<OriginFilter> aria-label="Who" variant="radio" value={filters.origin} onChange={(origin) => set({ origin })} options={ORIGINS.map((o) => ({ value: o.value, label: o.label, icon: false }))} />
        )}
      </div>
      <section className="cp-ui-pnl" aria-label="Timeline">
        <div className="cp-ui-pnl-h">
          <span className="cp-ui-pnl-t">Timeline</span>
          <SegmentedControl<LaneBy> className="cp-ui-sp" aria-label="Lanes" variant="tabs" value={lanes} onChange={setLanes} options={[{ value: 'project', label: 'By project', icon: false }, { value: 'agent', label: 'By agent', icon: false }]} />
        </div>
        <div className="cp-ui-pnl-b">{body}</div>
      </section>
    </div>
  )
}

// --- Policies ---------------------------------------------------------------------

const BAND_WORD = ['Interactive', 'You started', 'Agents started', 'Background', 'Maintenance']
const BAND_HOLDS = [['Agent session'], ['Shell job'], ['Subagent', 'Workflow run'], ['Worker'], ['Schedule']]
const WHEN_WORD: Record<string, string> = {
  budget_exceeded: 'Passes its budget',
  idle_timeout: 'Sits idle too long',
  max_duration: 'Runs too long',
  failed: 'Fails',
  pressure: 'Machine under pressure',
  diverged: 'Drifts from what was asked',
}
const DO_WORD: Record<string, string> = { notify: 'Tell me', ask: 'Ask me', pause: 'Pause it', stop: 'Stop it' }

export function PoliciesView({ host, configurationId, projects }: { host: Host; configurationId: string; projects: ProjectRow[] }) {
  const read = useCallback(() => fetchPoliciesBoard(host.iii), [host])
  const live = useRead(host, 'policies-board', read, ['control-plane::on-config-change', ...LIVE_EVENTS.slice(0, 3), ...SAMPLE_EVENTS, 'control-plane::on-federation-changed'])
  const names = useMemo(() => new Map(projects.map((p) => [p.id, p.name || p.id])), [projects])
  const { edit, settings } = useSettings(configurationId)
  if (live.loading) return <ResourcesLoading />
  if (live.error && !live.data) return <Failed headline="Couldn't load the policies" message={live.error} onRetry={live.refresh} />
  if (!live.data) return null
  const { policies, summary, active, leases, fleet } = live.data
  const { effective, enforceable, warnings } = policies
  const inactive = policies.inactive ?? []
  const name = (id: string) => names.get(id) ?? id
  const gauges = budgetGauges(effective, summary?.by_project ?? [], active, leases, name)
  const others = kindLimits(effective)
  const keep = effective.budgets.machine.reserve_memory_bytes
  const nested = nestedBudgets(fleet, gauges, summary?.by_project ?? [], active, name, summary?.cost_today?.usd ?? null)
  const noLimits = gauges.length === 0 && others.length === 0 && !keep
  return (
    <div className="cp-ui-col">
      <div className="cp-ui-hrow">
        <b className="cp-ui-weight">This machine's budget</b>
        <Button className="cp-ui-sp" size="sm" variant="secondary" onClick={edit}>
          <Settings size={16} />
          Edit budget
        </Button>
      </div>
      {warnings.length > 0 && (
        <StatusPanel
          variant="warn"
          headline={warnings.length === 1 ? "A rule can't run yet" : `${warnings.length} rules can't run yet`}
          detail={warnings.map((w) => w.replace(/`/g, '')).join(' ')}
          action={
            <Button size="sm" variant="secondary" onClick={edit}>
              Edit
            </Button>
          }
        />
      )}
      <div className="cp-ui-two">
        <section className="cp-ui-pnl" aria-label="Budgets">
          <div className="cp-ui-pnl-h">
            <span className="cp-ui-pnl-t">Budgets</span>
            <span className="cp-ui-meta">today</span>
          </div>
          <div className="cp-ui-pnl-b">
            {noLimits ? (
              <EmptyState icon={Minus} {...noLimitsWords(fleet)} action={{ label: 'Set a budget', onClick: edit }} compact />
            ) : (
              <>
                {gauges.length > 0 && <BudgetGauges gauges={gauges} />}
                {keep ? (
                  <div className="cp-ui-hrow">
                    <span>Memory kept free</span>
                    <b className="cp-ui-sp cp-ui-mono">{formatBytes(keep)}</b>
                  </div>
                ) : null}
                {others.map((o) => (
                  <div key={o.key} className="cp-ui-hrow">
                    <span>{o.label}</span>
                    <b className="cp-ui-sp cp-ui-mono">{o.value}</b>
                  </div>
                ))}
              </>
            )}
          </div>
        </section>
        <section className="cp-ui-pnl" aria-label="Priorities">
          <div className="cp-ui-pnl-h">
            <span className="cp-ui-pnl-t">Priorities</span>
            <span className="cp-ui-meta">first to last</span>
          </div>
          <ol className="cp-ui-pnl-b cp-ui-ladder" aria-label="Priorities, first to last">
            {effective.priorities.map((p, i) => (
              <li key={p} className={`cp-ui-band is-${i + 1}`}>
                <span className="cp-ui-qpin">{i + 1}</span>
                <b className="cp-ui-weight">{BAND_WORD[i] ?? p}</b>
                <span className="cp-ui-chips">
                  {(BAND_HOLDS[i] ?? []).map((h) => (
                    <span key={h} className="cp-ui-dchip">
                      {h}
                    </span>
                  ))}
                </span>
              </li>
            ))}
          </ol>
        </section>
      </div>
      <section className="cp-ui-pnl" aria-label="Rules">
        <div className="cp-ui-pnl-h">
          <span className="cp-ui-pnl-t">Rules</span>
          <span className="cp-ui-meta">when → then</span>
        </div>
        {effective.policies.length === 0 ? (
          <div className="cp-ui-pnl-b">
            <p className="cp-ui-meta">No rule acts on its own. Edit budget adds one.</p>
          </div>
        ) : (
          <ul className="cp-ui-pnl-b cp-ui-rules">
            {effective.policies.map((r, i) => {
              const when = `${WHEN_WORD[r.when] ?? r.when}${r.kinds.length > 0 ? ` · ${r.kinds.map(kindWord).join(', ')}` : ''}${r.level ? ` · ${r.level}` : ''}`
              const waits = inactive.filter((x) => x.when === r.when && x.action === r.do).map((x) => kindWord(x.kind))
              return (
                <li key={`${r.when}-${i}`} className={`cp-ui-rule${waits.length > 0 ? ' is-idle' : ''}`} aria-label={`When it ${when.toLowerCase()}, ${(DO_WORD[r.do] ?? r.do).toLowerCase()}${waits.length > 0 ? '. Waits for a budget.' : ''}`}>
                  <span className="cp-ui-dchip is-when">{when}</span>
                  <ArrowRight size={16} aria-hidden="true" />
                  <span className="cp-ui-dchip is-then">{DO_WORD[r.do] ?? r.do}</span>
                  {waits.length > 0 && <span className="cp-ui-meta">Waits until a budget is set for {waits.join(', ')}.</span>}
                </li>
              )
            })}
          </ul>
        )}
      </section>
      {fleet.on && (
        <section className="cp-ui-pnl" aria-label="Across my machines">
          <div className="cp-ui-pnl-h">
            <span className="cp-ui-pnl-t">Across my machines</span>
            <Badge className="cp-ui-sp" variant={fleet.stale ? 'warn' : 'default'}>
              iii cloud · {fleet.at != null ? `Updated ${formatRelative(fleet.at)}` : 'Updated —'}
            </Badge>
          </div>
          <div className="cp-ui-pnl-b">
            {fleet.stale && <StatusPanel variant="warn" headline="Budgets across machines are out of date" detail="They stopped counting until iii cloud sends them again. This machine's own budget still applies." />}
            {nested.length === 0 ? (
              <p className="cp-ui-meta">No budget across machines is set in iii cloud.</p>
            ) : (
              <>
                <div className="cp-ui-hrow cp-ui-meta">
                  <span className="cp-ui-key is-here">This machine</span>
                  <span className="cp-ui-key is-all">All my machines</span>
                  <span>They only tighten this machine's budget.</span>
                </div>
                <div className="cp-ui-gs">
                  {nested.map((n) => (
                    <NestedGauge key={n.key} here={n.here} all={n.all} fleetLimit={n.fleetLimit} ownLimit={n.ownLimit} text={n.unit === 'usd' ? usd(n.all) : String(n.all)} label={n.label} sub={`${n.sub} · of ${n.unit === 'usd' ? usd(n.fleetLimit) : n.fleetLimit}`} />
                  ))}
                </div>
              </>
            )}
          </div>
        </section>
      )}
      <section className="cp-ui-pnl" aria-label="What this machine can guarantee">
        <div className="cp-ui-pnl-h">
          <span className="cp-ui-pnl-t">What this machine can guarantee</span>
        </div>
        <div className="cp-ui-pnl-b">
          <GuaranteeMarks rows={guaranteeRows(enforceable)} />
        </div>
      </section>
      {settings}
    </div>
  )
}
