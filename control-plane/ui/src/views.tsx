import type { Host } from '@iii-dev/console-ui'
import { Badge, Button, EmptyState, SegmentedControl, Skeleton, StatusPanel } from '@iii-dev/console-ui'
import { formatBytes, formatRelative } from '@iii-dev/console-ui/format'
import { Activity, Check, Minus, RefreshCw, Settings } from '@iii-workers/icons'
import { useCallback, useMemo, useState } from 'react'
import { fetchHistoryPage, fetchPolicies, fetchResolved, fetchResourcesView, LIVE_EVENTS, SAMPLE_EVENTS } from './api'
import { useRead } from './live'
import { MemBar, Sparkline } from './ui'
import type { ActivitySummary, AttentionItem, Capabilities, HistoryEntry, PolicyConfig, ProjectRow } from './types'
import { actionWord, stateWord, toneOf } from './model'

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

const nameOf = (id: string | null, known: Map<string, ActivitySummary>) => (id ? (known.get(id)?.name ?? id.split(':').pop() ?? id) : 'Machine')

// --- Attention: recently resolved -------------------------------------------------

const RESOLVER_WORD: Record<string, string> = { user: 'you', agent: 'an agent', policy: 'a policy', cloud: 'iii cloud' }

function resolver(by: AttentionItem['resolved_by']): string {
  if (!by) return 'resolved'
  const type = by.actor?.type ?? ''
  const who = RESOLVER_WORD[type] ?? (type || 'someone')
  return by.origin && by.origin !== 'local' ? `by ${who} · ${by.origin}` : `by ${who} · here`
}

/** What was resolved, the result and who answered. */
export function RecentlyResolved({ host }: { host: Host }) {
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
            <b>{item.title ?? item.kind}</b>
            <span className="cp-ui-faint">
              {resolver(item.resolved_by)}
              {item.resolved_at ? ` · ${formatRelative(item.resolved_at)}` : ''}
            </span>
          </span>
        ))}
      </div>
    </section>
  )
}

// --- Resources --------------------------------------------------------------------

function Gauge({ label, value, fraction, series, warn }: { label: string; value: string; fraction?: number | null; series?: number[]; warn?: boolean }) {
  return (
    <div className="cp-ui-rc">
      <span className="cp-ui-k">{label}</span>
      <span className="cp-ui-v">{value}</span>
      {series ? <Sparkline values={series} label={label} width={140} /> : <MemBar fraction={fraction ?? null} warn={warn} />}
    </div>
  )
}

const YES = (v: unknown) => (v === true || v === 'full' ? 'Yes' : v === false || v === 'none' || v == null ? 'No' : 'Partial')

/** The three things the machine can guarantee, from what the system worker can do. */
function guaranteeRows(c: Capabilities): [string, string][] {
  const both = (a: unknown, b: unknown) => (a === true && b === true ? true : a === true || b === true ? 'partial' : false)
  return [
    ['CPU and memory monitoring', YES(both(c.cpu_monitoring, c.memory_monitoring))],
    ['Hard limits', YES(both(c.cpu_hard_limit, c.memory_hard_limit))],
    ['Process grouping', YES(c.process_grouping)],
  ]
}

export function ResourcesView({ host, active, projects, onOpen, onStop }: { host: Host; active: ActivitySummary[]; projects: ProjectRow[]; onOpen: (id: string) => void; onStop: (a: ActivitySummary) => void }) {
  const read = useCallback(() => fetchResourcesView(host.iii), [host])
  const live = useRead(host, 'resources-view', read, SAMPLE_EVENTS)
  const known = useMemo(() => new Map(active.map((a) => [a.id, a])), [active])
  const names = useMemo(() => new Map(projects.map((p) => [p.id, p.name || p.id])), [projects])
  if (live.loading) return <Loading />
  if (live.error && !live.data) return <Failed headline="Couldn't read resources" message={live.error} onRetry={live.refresh} />
  if (!live.data) return null
  const { summary, cpu, leases } = live.data
  const m = summary.machine
  const guarantees = guaranteeRows(summary.capabilities)
  const maxRss = Math.max(1, ...summary.top.map((a) => a.rss_bytes ?? 0))
  return (
    <div className="cp-ui-col">
      {m == null ? (
        <StatusPanel
          variant="info"
          headline="Resource numbers need the system worker"
          detail="Without it the control plane can still list what runs, but not how much it uses."
        />
      ) : (
        <>
          {(m.pressure === 'warning' || m.pressure === 'critical') && (
            <StatusPanel variant={m.pressure === 'critical' ? 'alert' : 'warn'} headline="Under pressure" detail="New work waits its turn." />
          )}
          <section className="cp-ui-res3" aria-label="This machine">
            <Gauge label="CPU" value={m.cpu_percent != null ? `${Math.round(m.cpu_percent)}%` : '—'} series={cpu.map((p) => p.cpu_percent ?? 0)} />
            <Gauge
              label="Memory"
              value={m.memory_used != null && m.memory_total ? `${formatBytes(m.memory_used)} of ${formatBytes(m.memory_total)}` : '—'}
              fraction={m.memory_used != null && m.memory_total ? m.memory_used / m.memory_total : null}
              warn={m.pressure === 'warning' || m.pressure === 'critical'}
            />
            <Gauge label="Pressure" value={m.pressure ? m.pressure.charAt(0).toUpperCase() + m.pressure.slice(1) : '—'} fraction={m.pressure === 'critical' ? 1 : m.pressure === 'warning' ? 0.66 : m.pressure === 'normal' ? 0.2 : null} warn={m.pressure === 'warning' || m.pressure === 'critical'} />
          </section>
        </>
      )}
      <section className="cp-ui-pnl" aria-label="Who is using it">
        <div className="cp-ui-pnl-h">
          <span className="cp-ui-pnl-t">Who is using it</span>
        </div>
        <div className="cp-ui-pnl-b">
          {summary.by_project.map((p) => (
            <div key={p.project_id} className="cp-ui-hrow">
              <b className="cp-ui-weight">{names.get(p.project_id) ?? p.project_id}</b>
              <span className="cp-ui-meta">
                {p.active_count} active
                {p.cpu_percent != null ? ` · ${Math.round(p.cpu_percent)}%` : ''}
                {p.rss_bytes != null ? ` · ${formatBytes(p.rss_bytes)}` : ''}
                {p.cost_today_usd > 0 ? ` · $${p.cost_today_usd.toFixed(2)}` : ''}
              </span>
            </div>
          ))}
          {summary.top.length === 0 ? (
            <p className="cp-ui-meta">No activity is using measurable resources.</p>
          ) : (
            summary.top.map((a) => (
              <div key={a.id} className="cp-ui-use">
                <button type="button" className="cp-ui-trmain" onClick={() => onOpen(a.id)}>
                  <span className="cp-ui-lb">{a.label}</span>
                  <span className="cp-ui-nm">{a.name}</span>
                </button>
                <span className="cp-ui-bar-track" aria-hidden="true">
                  <i style={{ width: `${Math.max(2, Math.round(((a.rss_bytes ?? 0) / maxRss) * 100))}%` }} />
                </span>
                <span className="cp-ui-meta">
                  {a.cpu_percent != null ? `${Math.round(a.cpu_percent)}% · ` : ''}
                  {a.rss_bytes != null ? formatBytes(a.rss_bytes) : '—'}
                </span>
                {a.capabilities.includes('stop') && (
                  <Button size="sm" variant="ghost" onClick={() => onStop(a)}>
                    {actionWord('stop')}
                  </Button>
                )}
              </div>
            ))
          )}
        </div>
      </section>
      {summary.ports.length > 0 && (
        <section className="cp-ui-pnl" aria-label="Ports">
          <div className="cp-ui-pnl-h">
            <span className="cp-ui-pnl-t">Ports</span>
            <span className="cp-ui-meta">{summary.ports.length} listening</span>
          </div>
          <div className="cp-ui-pnl-b">
            {summary.ports.map((p) => (
              <div key={`${p.address}:${p.port}:${p.pid}`} className="cp-ui-hrow">
                <span className="cp-ui-mono">:{p.port}</span>
                <span className="cp-ui-meta">{p.activity_id ? nameOf(p.activity_id, known) : 'Not tied to an activity'}</span>
              </div>
            ))}
          </div>
        </section>
      )}
      {leases.length > 0 && (
        <section className="cp-ui-pnl" aria-label="Waiting to start">
          <div className="cp-ui-pnl-h">
            <span className="cp-ui-pnl-t">Waiting to start</span>
          </div>
          <div className="cp-ui-pnl-b cp-ui-tokens">
            {leases.map((l, i) => (
              <span key={String(l.lease_id ?? i)} className="cp-ui-token">
                <b>{l.class ?? 'Work'}</b>
                <span className="cp-ui-faint">{l.position != null ? `waiting ${l.position}` : (l.state ?? 'running')}</span>
              </span>
            ))}
          </div>
        </section>
      )}
      <Guarantees rows={guarantees} />
    </div>
  )
}

function Guarantees({ rows }: { rows: [string, string][] }) {
  return (
    <section className="cp-ui-col" aria-label="What this machine can guarantee">
      <span className="cp-ui-meta">What this machine can guarantee</span>
      <div className="cp-ui-res3">
        {rows.map(([k, v]) => (
          <div key={k} className="cp-ui-rc">
            <span className="cp-ui-k">{k}</span>
            <span className="cp-ui-v">{v}</span>
          </div>
        ))}
      </div>
    </section>
  )
}

// --- History ----------------------------------------------------------------------

const TYPE_FILTERS = [
  { value: 'all', label: 'All', types: null },
  { value: 'commands', label: 'Commands', types: ['command'] },
  { value: 'state', label: 'State changes', types: ['state'] },
  { value: 'attention', label: 'Asked you', types: ['attention'] },
] as const
type TypeFilter = (typeof TYPE_FILTERS)[number]['value']

function entryWords(e: HistoryEntry): string {
  if (e.type === 'state') return `${stateWord(e.from ?? 'unknown')} → ${stateWord(e.to ?? 'unknown')}`
  if (e.type === 'command') return [e.to, e.detail].filter(Boolean).join(' · ') || 'Command'
  return [e.type.replace(/_/g, ' '), e.to, e.detail].filter(Boolean).join(' · ')
}

export function HistoryView({ host, active, onOpen, filter, onFilter }: {
  host: Host
  active: ActivitySummary[]
  onOpen: (id: string) => void
  filter: TypeFilter
  onFilter: (f: TypeFilter) => void
}) {
  const types = TYPE_FILTERS.find((f) => f.value === filter)?.types ?? null
  const [more, setMore] = useState<HistoryEntry[]>([])
  const [cursor, setCursor] = useState<string | null | undefined>(undefined)
  const [busy, setBusy] = useState(false)
  const read = useCallback(() => fetchHistoryPage(host.iii, types ? [...types] : null, null), [host, types])
  const live = useRead(host, `history-${filter}`, read, LIVE_EVENTS)
  const known = useMemo(() => new Map(active.map((a) => [a.id, a])), [active])
  const entries = [...(live.data?.entries ?? []), ...more]
  const next = cursor === undefined ? (live.data?.cursor ?? null) : cursor
  const loadMore = async () => {
    if (!next) return
    setBusy(true)
    try {
      const page = await fetchHistoryPage(host.iii, types ? [...types] : null, next)
      setMore((m) => [...m, ...page.entries])
      setCursor(page.cursor)
    } finally {
      setBusy(false)
    }
  }
  const changeFilter = (f: TypeFilter) => {
    setMore([])
    setCursor(undefined)
    onFilter(f)
  }
  let body: React.ReactNode
  if (live.loading) body = <Loading />
  else if (live.error && !live.data) body = <Failed headline="Couldn't load the history" message={live.error} onRetry={live.refresh} />
  else if (entries.length === 0)
    body = filter === 'all' ? (
      <EmptyState icon={Activity} title="No history yet" description="Changes to what runs on this machine are kept here." compact />
    ) : (
      <EmptyState icon={Activity} title="Nothing matches these filters" description="Try another kind of event." action={{ label: 'Clear filters', onClick: () => changeFilter('all') }} compact />
    )
  else
    body = (
      <ol className="cp-ui-events" aria-label="History, newest first">
        {entries.map((e) => (
          <li key={e.seq} className="cp-ui-ev">
            <span className="cp-ui-meta cp-ui-ev-t">{e.at ? new Date(e.at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false }) : '—'}</span>
            <span className={`cp-ui-ev-dot cp-ui-t-${e.type === 'state' ? toneOf({ observed_state: e.to ?? 'unknown' }) : 'run'}`} aria-hidden="true" />
            {e.activity_id ? (
              <button type="button" className="cp-ui-trmain" onClick={() => onOpen(e.activity_id as string)}>
                <span className="cp-ui-nm">{nameOf(e.activity_id, known)}</span>
              </button>
            ) : (
              <span className="cp-ui-nm">Machine</span>
            )}
            <Badge variant="default">{e.type.replace(/_/g, ' ')}</Badge>
            <span className="cp-ui-meta cp-ui-trunc">{entryWords(e)}</span>
          </li>
        ))}
      </ol>
    )
  return (
    <div className="cp-ui-col">
      <SegmentedControl<TypeFilter> aria-label="Kind of event" variant="tabs" value={filter} onChange={changeFilter} options={TYPE_FILTERS.map((f) => ({ value: f.value, label: f.label, icon: false }))} />
      {body}
      {next && (
        <Button variant="secondary" size="sm" disabled={busy} onClick={loadMore}>
          Show older
        </Button>
      )}
    </div>
  )
}
export type { TypeFilter }

// --- Policies ---------------------------------------------------------------------

const BAND_WORD = ['Interactive', 'You started', 'Agents started', 'Background', 'Maintenance']
const BAND_HOLDS = ['Agent session', 'Shell job', 'Subagent · Workflow run', 'Worker', 'Scheduled task']
const WHEN_WORD: Record<string, string> = {
  budget_exceeded: 'Passes its budget',
  idle_timeout: 'Sits idle too long',
  max_duration: 'Runs too long',
  failed: 'Fails',
  pressure: 'Machine under pressure',
  diverged: 'Drifts from what was asked',
}
const DO_WORD: Record<string, string> = { notify: 'Tell me', ask: 'Ask me', pause: 'Pause it', stop: 'Stop it' }

function openConfiguration(root: HTMLElement | null) {
  const gear = root?.closest('[data-iii-ui]')?.parentElement?.querySelector<HTMLButtonElement>('button[aria-label*="onfig" i], button[aria-label*="etting" i]')
  gear?.click()
}

function budgetRows(config: PolicyConfig, names: Map<string, string>): { key: string; label: string; value: string }[] {
  const rows: { key: string; label: string; value: string }[] = []
  const machine = config.budgets.machine
  if (machine.reserve_memory_bytes) rows.push({ key: 'reserve', label: 'Memory kept free', value: formatBytes(machine.reserve_memory_bytes) })
  for (const [cls, n] of Object.entries(machine.max_concurrent ?? {})) if (n != null) rows.push({ key: `c-${cls}`, label: `${cls} at once`, value: String(n) })
  for (const [id, b] of Object.entries(config.budgets.projects)) {
    const name = names.get(id) ?? id
    if (b.daily_cost_usd != null) rows.push({ key: `p-${id}-cost`, label: `${name} · cost per day`, value: `$${b.daily_cost_usd.toFixed(2)}` })
    if (b.max_concurrent_agents != null) rows.push({ key: `p-${id}-agents`, label: `${name} · agents at once`, value: String(b.max_concurrent_agents) })
    if (b.max_memory_bytes != null) rows.push({ key: `p-${id}-mem`, label: `${name} · memory`, value: formatBytes(b.max_memory_bytes) })
  }
  for (const [kind, b] of Object.entries(config.budgets.kinds)) {
    if (b.max_cost_usd != null) rows.push({ key: `k-${kind}-cost`, label: `${kind} · cost`, value: `$${b.max_cost_usd.toFixed(2)}` })
    if (b.max_duration_s != null) rows.push({ key: `k-${kind}-dur`, label: `${kind} · longest run`, value: `${Math.round(b.max_duration_s / 60)} min` })
    if (b.idle_timeout_s != null) rows.push({ key: `k-${kind}-idle`, label: `${kind} · idle for`, value: `${Math.round(b.idle_timeout_s / 60)} min` })
  }
  return rows
}

export function PoliciesView({ host, projects }: { host: Host; projects: ProjectRow[] }) {
  const read = useCallback(() => fetchPolicies(host.iii), [host])
  const live = useRead(host, 'policies', read, ['control-plane::on-config-change'])
  const names = useMemo(() => new Map(projects.map((p) => [p.id, p.name || p.id])), [projects])
  const [anchor, setAnchor] = useState<HTMLElement | null>(null)
  const edit = () => openConfiguration(anchor)
  if (live.loading) return <Loading />
  if (live.error && !live.data) return <Failed headline="Couldn't load the policies" message={live.error} onRetry={live.refresh} />
  if (!live.data) return null
  const { effective, enforceable, warnings } = live.data
  const budgets = budgetRows(effective, names)
  const rulesOn = effective.policies.length
  return (
    <div className="cp-ui-col" ref={setAnchor}>
      <div className="cp-ui-hrow">
        <b className="cp-ui-weight">This machine's limits</b>
        <Button className="cp-ui-sp" size="sm" variant="secondary" onClick={edit}>
          <Settings size={16} />
          Edit limits
        </Button>
      </div>
      {warnings.length > 0 && (
        <StatusPanel
          variant="warn"
          headline={warnings.length === 1 ? "A rule can't act yet" : `${warnings.length} rules can't act yet`}
          detail={warnings.map((w) => w.replace(/`/g, '')).join(' ')}
          action={
            <Button size="sm" variant="secondary" onClick={edit}>
              Edit
            </Button>
          }
        />
      )}
      <section className="cp-ui-pnl" aria-label="Budgets">
        <div className="cp-ui-pnl-h">
          <span className="cp-ui-pnl-t">Budgets</span>
        </div>
        <div className="cp-ui-pnl-b">
          {budgets.length === 0 ? (
            <EmptyState icon={Minus} title="No limits are set" description="Agents start work as soon as they ask." action={{ label: 'Set limits', onClick: edit }} compact />
          ) : (
            budgets.map((b) => (
              <div key={b.key} className="cp-ui-hrow">
                <span>{b.label}</span>
                <b className="cp-ui-sp cp-ui-mono">{b.value}</b>
              </div>
            ))
          )}
        </div>
      </section>
      <section className="cp-ui-pnl" aria-label="Priorities">
        <div className="cp-ui-pnl-h">
          <span className="cp-ui-pnl-t">Priorities</span>
          <span className="cp-ui-meta">first to last</span>
        </div>
        <ol className="cp-ui-pnl-b cp-ui-ladder">
          {effective.priorities.map((p, i) => (
            <li key={p} className="cp-ui-hrow">
              <span className="cp-ui-qpin">{i + 1}</span>
              <b className="cp-ui-weight">{BAND_WORD[i] ?? p}</b>
              <span className="cp-ui-meta">{BAND_HOLDS[i] ?? ''}</span>
            </li>
          ))}
        </ol>
      </section>
      <section className="cp-ui-pnl" aria-label="Rules">
        <div className="cp-ui-pnl-h">
          <span className="cp-ui-pnl-t">Rules</span>
          <span className="cp-ui-meta">when → then</span>
        </div>
        <ul className="cp-ui-pnl-b cp-ui-rules">
          {effective.policies.map((r, i) => (
            <li key={`${r.when}-${i}`} className="cp-ui-hrow">
              <span className="cp-ui-token">
                {WHEN_WORD[r.when] ?? r.when}
                {r.kinds.length > 0 ? ` · ${r.kinds.join(', ')}` : ''}
                {r.level ? ` · ${r.level}` : ''}
              </span>
              <span aria-hidden="true">→</span>
              <span className="cp-ui-token is-then">{DO_WORD[r.do] ?? r.do}</span>
            </li>
          ))}
        </ul>
      </section>
      <Guarantees rows={guaranteeRows(enforceable)} />
      <p className="cp-ui-meta">
        {budgets.length} {budgets.length === 1 ? 'budget' : 'budgets'} · {rulesOn} {rulesOn === 1 ? 'rule' : 'rules'} on
      </p>
    </div>
  )
}
