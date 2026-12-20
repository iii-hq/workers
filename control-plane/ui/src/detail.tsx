/** The record of one activity, as its own pane: what it is, why it runs, what it uses, what stopping it would do. */

import {
  Button,
  Chip,
  EmptyState,
  type Host,
  IconButton,
  type PageRenderProps,
  PageBody,
  PageHeader,
  PageMain,
  PageShell,
  Skeleton,
  StatusBar,
  StatusDot,
  StatusPanel,
} from '@iii-dev/console-ui'
import { formatBytes, formatDuration, formatRelative } from '@iii-dev/console-ui/format'
import { useContainerNarrow } from '@iii-dev/console-ui/hooks'
import { Activity, ArrowLeft, ChevronDown, ChevronRight, Cloud, Link, RefreshCw, ShieldCheck, TriangleAlert, Unplug, X } from '@iii-workers/icons'
import { useEffect, useMemo, useState } from 'react'
import { type DetailSnapshot } from './api'
import { glyphIcon, TILE_GLYPH } from './glyphs'
import { type PathLayout, pathLayout } from './layout'
import { useDetail } from './live'
import {
  actionWord,
  fromCloud,
  glyphOf,
  impactCounts,
  managedByIii,
  pathOf,
  relationsOf,
  rowActions,
  stateWord,
  startedBy,
  toneOf,
} from './model'
import { PreviewHost } from './preview'
import type { ActivityDetail, ActivitySummary, HistoryEntry, PreviewRequest, ProjectRow, UsagePoint } from './types'
import { CountTile, FactList, NodeChip, Sparkline } from './ui'
import { ToneDot } from './work'

const NOT_FOUND = /not.?found|no such/i

function PathMap({ layout, label, onOpen }: { layout: PathLayout; label: string; onOpen: (id: string) => void }) {
  return (
    // lint-allow no-inline-svg: the explain path is drawn data
    <svg className={`cp-ui-mapsvg is-path ${layout.vertical ? 'is-vertical' : ''}`} viewBox={`0 0 ${layout.width} ${layout.height}`} width={layout.width} height={layout.height} role="group" aria-label={label}>
      <g>
        {layout.edges.map((e) => (
          <path key={e.id} className={`cp-ui-ed is-${e.kind} ${e.kind === 'spawn' ? 'is-lit' : ''}`} d={e.d} />
        ))}
      </g>
      <g>
        {layout.nodes.map((n) => {
          const Icon = n.role === 'you' ? ShieldCheck : glyphIcon(glyphOf(n.kind))
          const clickable = n.role !== 'you' && n.role !== 'self'
          return (
            // biome-ignore lint/a11y/useSemanticElements: an SVG group cannot be a <button>
            <g
              key={n.id}
              className={`cp-ui-nd cp-ui-pn is-${n.role} ${clickable ? 'is-click' : ''}`}
              transform={`translate(${n.x} ${n.y})`}
              role={clickable ? 'button' : undefined}
              tabIndex={clickable ? 0 : undefined}
              aria-label={`${n.name}`}
              onClick={clickable ? () => onOpen(n.id) : undefined}
              onKeyDown={clickable ? (e) => (e.key === 'Enter' || e.key === ' ') && onOpen(n.id) : undefined}
            >
              <circle className="cp-ui-core" r={n.role === 'self' ? 22 : 17} />
              <g transform={`translate(${-TILE_GLYPH} ${-TILE_GLYPH})`}>
                <Icon size={TILE_GLYPH * 2} />
              </g>
              <text className="cp-ui-nl" y={layout.vertical ? 4 : (n.role === 'self' ? 22 : 17) + 16} x={layout.vertical ? (n.role === 'self' ? 22 : 17) + 10 : 0}>
                {n.name.length > 20 ? `${n.name.slice(0, 19)}…` : n.name}
              </text>
            </g>
          )
        })}
      </g>
    </svg>
  )
}

/** The state of the activity over its history: one bar per stretch, markers for commands. */
function HistoryLane({ entries, activity, onOpenHistory }: { entries: HistoryEntry[]; activity: ActivityDetail; onOpenHistory: () => void }) {
  const states = entries
    .filter((e) => e.type === 'state' && e.at != null)
    .sort((a, b) => (a.at ?? 0) - (b.at ?? 0))
  const commands = entries.filter((e) => e.type === 'command' && e.at != null)
  const start = activity.started_at ?? states[0]?.at ?? Date.now()
  const end = activity.finished_at ?? Date.now()
  const span = Math.max(1, end - start)
  const pct = (t: number) => Math.max(0, Math.min(100, ((t - start) / span) * 100))
  const bars = states.map((e, i) => ({
    key: e.seq,
    tone: toneOf({ observed_state: e.to ?? 'unknown' }),
    left: pct(e.at ?? start),
    width: Math.max(1.5, pct(states[i + 1]?.at ?? end) - pct(e.at ?? start)),
  }))
  return (
    <section className="cp-ui-pnl" aria-label="History">
      <div className="cp-ui-pnl-h">
        <span className="cp-ui-pnl-t">History</span>
        <Button className="cp-ui-sp" size="sm" variant="ghost" onClick={onOpenHistory}>
          Open History
        </Button>
      </div>
      <div className="cp-ui-pnl-b">
        {entries.length === 0 ? (
          <p className="cp-ui-meta">Nothing has changed yet.</p>
        ) : (
          <>
            <div className="cp-ui-lane" role="img" aria-label={`${bars.length} state changes and ${commands.length} commands`}>
              {bars.map((b) => (
                <span key={b.key} className={`cp-ui-bar cp-ui-t-${b.tone}`} style={{ left: `${b.left}%`, width: `${b.width}%` }} />
              ))}
              {commands.map((c) => (
                <span key={c.seq} className="cp-ui-mk" style={{ left: `${pct(c.at ?? start)}%` }} title={c.to ?? 'command'} />
              ))}
            </div>
            <div className="cp-ui-ticks">
              <span>{formatRelative(start)} ago</span>
              <span>{activity.finished_at ? formatRelative(activity.finished_at) + ' ago' : 'now'}</span>
            </div>
          </>
        )}
      </div>
    </section>
  )
}

function Resources({ activity, usage }: { activity: ActivityDetail; usage: UsagePoint[] }) {
  const cpu = usage.map((u) => u.cpu_percent ?? 0)
  const rss = usage.map((u) => (u.rss_bytes ?? 0) / 1048576)
  const port = activity.ports?.[0] ?? activity.local_port_targets?.[0]
  return (
    <div className="cp-ui-res3">
      <div className="cp-ui-rc">
        <span className="cp-ui-k">CPU</span>
        <span className="cp-ui-v">{activity.cpu_percent != null ? `${Math.round(activity.cpu_percent)}%` : '—'}</span>
        <Sparkline values={cpu} label="CPU over the last readings" width={96} />
      </div>
      <div className="cp-ui-rc">
        <span className="cp-ui-k">Memory</span>
        <span className="cp-ui-v">{activity.rss_bytes != null ? formatBytes(activity.rss_bytes) : '—'}</span>
        <Sparkline values={rss} label="Memory over the last readings" width={96} />
      </div>
      <div className="cp-ui-rc">
        <span className="cp-ui-k">Listens on</span>
        <span className="cp-ui-v cp-ui-mono">{port != null ? `:${port}` : '—'}</span>
        {port != null && (
          <span className="cp-ui-hrow is-tight">
            <StatusDot tone="ok" />
            <span className="cp-ui-meta">open</span>
          </span>
        )}
      </div>
    </div>
  )
}

function TechnicalDetails({ activity }: { activity: ActivityDetail }) {
  const [open, setOpen] = useState(false)
  const rows = [
    { label: 'Id', value: activity.id, mono: true },
    { label: 'Provider', value: activity.provider, mono: true },
    { label: 'Kind', value: activity.kind, mono: true },
    { label: 'Process', value: activity.process?.pid != null ? String(activity.process.pid) : '—', mono: true },
    { label: 'Instance', value: activity.instance_id ?? '—', mono: true },
  ]
  return (
    <section className="cp-ui-pnl" aria-label="Technical details">
      <div className="cp-ui-pnl-h">
        <IconButton label={open ? 'Hide technical details' : 'Show technical details'} size="xs" variant="ghost" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
        </IconButton>
        <span className="cp-ui-pnl-t">Technical details</span>
        <span className="cp-ui-meta">ids · provider · process</span>
      </div>
      {open && (
        <div className="cp-ui-pnl-b">
          <FactList rows={rows} />
        </div>
      )}
    </section>
  )
}

export function DetailLoading() {
  return (
    <div className="cp-ui-col" role="status" aria-label="Loading this activity">
      <div className="cp-ui-mapw is-strip">
        <div className="cp-ui-state">
          <p>Following its path…</p>
        </div>
      </div>
      <div className="cp-ui-hrow">
        <Skeleton className="cp-ui-sk" style={{ width: 88, height: 24 }} />
        <Skeleton className="cp-ui-sk" style={{ width: 80, height: 24 }} />
        <Skeleton className="cp-ui-sk" style={{ width: 96, height: 24 }} />
      </div>
      <div className="cp-ui-res3">
        {[0, 1, 2].map((i) => (
          <Skeleton key={i} className="cp-ui-sk is-tile" />
        ))}
      </div>
    </div>
  )
}

function DetailBody({
  host,
  data,
  narrow,
  onOpen,
  onPreview,
  onOpenHistory,
  onChanged,
}: {
  host: Host
  data: DetailSnapshot
  narrow: boolean
  onOpen: (id: string) => void
  onPreview: (request: PreviewRequest) => void
  onOpenHistory: () => void
  onChanged: () => void
}) {
  const { explain } = data
  const activity = data.get.activity
  const tone = toneOf(activity)
  const impact = impactCounts(explain)
  const chain = useMemo(() => pathOf(explain), [explain])
  const you = explain.initiated_by.owner_type === 'user'
  const layout = useMemo(
    () =>
      pathLayout(
        chain.map((c) => ({ id: c.id, name: c.name, kind: c.kind })),
        you,
        explain.depends_on.map((d) => ({ id: d.activity_id, name: d.name, kind: 'other' })),
        explain.dependents.map((d) => ({ id: d.activity_id, name: d.name, kind: 'other' })),
        narrow,
      ),
    [chain, you, explain, narrow],
  )
  const relations = relationsOf(data.get.relations)
  const orphan = data.get.attention.find((a) => a.kind === 'orphan')
  const managed = managedByIii(activity)
  const unknown = activity.observed_state === 'unknown'
  const { depends_on, dependents } = explain
  const parentRelation = explain.reason.code === 'spawned_by' ? explain.reason.activity_id : null
  void relations
  return (
    <div className="cp-ui-col">
      <div className="cp-ui-hrow cp-ui-mast">
        <Chip selected>
          <ToneDot activity={activity} />
          {stateWord(activity.observed_state)}
        </Chip>
        {!unknown && activity.health !== 'unknown' && (
          <Chip>
            <StatusDot tone={activity.health === 'healthy' ? 'ok' : activity.health === 'degraded' ? 'warn' : 'alert'} />
            {activity.health === 'healthy' ? 'Healthy' : activity.health === 'degraded' ? 'Degraded' : 'Unhealthy'}
          </Chip>
        )}
        <Chip>{managed ? (activity.management === 'adopted' ? 'Adopted' : 'Managed') : 'Observed'}</Chip>
        {orphan && <Chip tone="warning">Orphan</Chip>}
        {fromCloud(activity) && (
          <Chip>
            <Cloud size={16} />
            From iii cloud
          </Chip>
        )}
        {explain.activity.project.id && (
          <Chip>{explain.activity.project.name ?? explain.activity.project.id}</Chip>
        )}
        {activity.started_at != null && (
          <span className="cp-ui-meta cp-ui-not-phone">
            Started {formatRelative(activity.started_at)} ago
            {explain.activity.running_for_ms != null ? ` · ${tone === 'done' ? 'ran' : 'running'} for ${formatDuration(explain.activity.running_for_ms)}` : ''}
          </span>
        )}
      </div>

      {unknown ? (
        <StatusPanel
          variant="warn"
          icon={<Unplug size={16} />}
          headline="Can't see this right now"
          detail="Its worker disconnected. This is what iii knew when it last heard from it."
        />
      ) : !managed ? (
        <p className="cp-ui-desc">iii can see this but doesn't manage it. Adopt it to be able to stop it from here.</p>
      ) : orphan ? (
        <p className="cp-ui-desc">Its agent finished; nothing else uses it.</p>
      ) : null}

      <div className={`cp-ui-a2 ${narrow ? 'is-narrow' : ''}`}>
        <div className={`cp-ui-mapw is-path ${unknown ? 'is-dim' : ''}`}>
          <div className="cp-ui-mapscroll">
            <PathMap layout={layout} label={`The path from where it started to ${activity.name}`} onOpen={onOpen} />
          </div>
          <div className="cp-ui-mapbar">
            <span className="cp-ui-lg">Started it</span>
            <span className="cp-ui-lg">Depends on · used by</span>
          </div>
        </div>
        <div className="cp-ui-stack">
          <section className="cp-ui-pnl" aria-label="Why it's running">
            <div className="cp-ui-pnl-h">
              <span className="cp-ui-pnl-t">Started by</span>
            </div>
            <div className="cp-ui-pnl-b">
              <p className="cp-ui-reason">{explain.reason.text}</p>
              <nav className="cp-ui-bc" aria-label="Where it started">
                <b>{startedBy(explain)}</b>
                {chain.map((c, i) => (
                  <span key={c.id} className="cp-ui-bc-i">
                    <ChevronRight size={16} />
                    {i === chain.length - 1 ? <b>{c.name}</b> : (
                      <button type="button" onClick={() => onOpen(c.id)}>
                        {c.name}
                      </button>
                    )}
                  </span>
                ))}
              </nav>
            </div>
          </section>

          <Resources activity={activity} usage={data.usage} />

          <section className="cp-ui-pnl" aria-label="Relations">
            <div className="cp-ui-pnl-h">
              <Link size={16} />
              <span className="cp-ui-pnl-t">Relations</span>
            </div>
            <div className="cp-ui-pnl-b">
              <div className="cp-ui-rel">
                <span className="iii-ui-eyebrow">Depends on</span>
                <span className="cp-ui-hrow">
                  {depends_on.length === 0 ? <span className="cp-ui-meta">Nothing</span> : depends_on.map((d) => <NodeChip key={d.activity_id} glyph="other" name={d.name} square onClick={() => onOpen(d.activity_id)} />)}
                </span>
                <span className="iii-ui-eyebrow">Used by</span>
                <span className="cp-ui-hrow">
                  {dependents.length === 0 ? <span className="cp-ui-meta">Nothing</span> : dependents.map((d) => <NodeChip key={d.activity_id} glyph="other" name={d.name} onClick={() => onOpen(d.activity_id)} />)}
                </span>
                {parentRelation && (
                  <>
                    <span className="iii-ui-eyebrow">Parent</span>
                    <span className="cp-ui-hrow">
                      <NodeChip glyph="other" name={chain[chain.length - 2]?.name ?? 'Parent'} onClick={() => onOpen(parentRelation)} />
                    </span>
                  </>
                )}
              </div>
            </div>
          </section>

          {managed && !unknown && tone !== 'done' && (
            <StatusPanel
              variant={explain.safe_to_stop ? 'success' : 'warn'}
              icon={explain.safe_to_stop ? <ShieldCheck size={16} /> : <TriangleAlert size={16} />}
              headline={explain.safe_to_stop ? 'Safe to stop' : 'Not safe to stop'}
              detail={
                explain.safe_to_stop
                  ? 'Nothing outside it depends on it.'
                  : 'Other work depends on it. The preview shows what would change.'
              }
            />
          )}
          {managed && !unknown && explain.stop_impact.length > 0 && (
            <div className="cp-ui-cts is-three" role="group" aria-label="If you stop it">
              <CountTile tone="stop" icon={<X size={16} />} n={impact.stopsToo} word="stops too" />
              <CountTile tone="aff" icon={<TriangleAlert size={16} />} n={impact.losesTarget} word="loses its target" />
              <CountTile tone="keep" icon={<Link size={16} />} n={impact.keptShared} word="kept, shared" />
            </div>
          )}

          <HistoryLane entries={data.history} activity={activity} onOpenHistory={onOpenHistory} />
          <TechnicalDetails activity={activity} />
        </div>
      </div>
      {orphan && (
        <div className="cp-ui-hrow">
          <Button
            variant="secondary"
            onClick={async () => {
              await host.iii.call('control-plane::attention::respond', { item_id: orphan.id, action_id: 'keep' }).catch(() => undefined)
              onChanged()
            }}
          >
            Keep
          </Button>
        </div>
      )}
    </div>
  )
}

/** The pane: header with the activity's actions, the body for each state. */
export function ActivityDetailPage({
  host,
  activityId,
  onBack,
  onOpen,
  onNavigate,
  pane,
}: {
  host: Host
  activityId: string | null
  onBack?: () => void
  onOpen: (id: string) => void
  onNavigate: (view: 'work' | 'attention' | 'resources' | 'history' | 'policies' | 'sharing') => void
  pane: Pick<PageRenderProps, 'onRequestClose' | 'panelSide'>
}) {
  const live = useDetail(host, activityId)
  const { ref, narrow } = useContainerNarrow({ below: 720 })
  const [request, setRequest] = useState<PreviewRequest | null>(null)
  const detail = live.data
  const activity: ActivitySummary | ActivityDetail | undefined = detail?.get.activity
  const Icon = activity ? glyphIcon(glyphOf(activity.kind)) : Activity
  const actions = activity ? rowActions(activity) : []
  const known = useMemo(() => new Map(activity ? [[activity.id, activity as ActivitySummary]] : []), [activity])
  // The stop preview titles its groups by project name.
  const [projects, setProjects] = useState<ProjectRow[]>([])
  useEffect(() => {
    host.iii
      .call<{ projects: ProjectRow[] }>('control-plane::projects::list', {})
      .then((r) => setProjects(r.projects ?? []))
      .catch(() => {})
  }, [host])
  const gone = live.error != null && NOT_FOUND.test(live.error)

  const header = (
    <PageHeader
      icon={<Icon />}
      title={activity?.label ?? (gone ? 'Activity' : '')}
      description={activity ? <span className="cp-ui-mono">{activity.name}</span> : undefined}
      onClose={pane.onRequestClose}
      actions={
        <>
          {onBack && (
            <IconButton label="Back to Work" size="sm" variant="ghost" onClick={onBack}>
              <ArrowLeft size={16} />
            </IconButton>
          )}
          {activity && !managedByIii(activity) && (
            <Button size="sm" variant="primary" onClick={() => setRequest({ action: 'adopt', target: { activity_id: activity.id }, title: activity.name })}>
              Adopt
            </Button>
          )}
          {activity &&
            actions.map((action, index) => (
              <Button
                key={action}
                size="sm"
                variant={index === 0 && action === 'stop' ? 'secondary' : 'secondary'}
                onClick={() => setRequest({ action, target: { activity_id: activity.id }, title: activity.name })}
              >
                {actionWord(action)}
              </Button>
            ))}
        </>
      }
    />
  )

  return (
    <PageShell>
      {header}
      <PageBody side={pane.panelSide}>
        <PageMain>
          <div className="cp-ui-pane" ref={ref}>
            {activityId == null ? (
              <EmptyState icon={Activity} title="No activity open" description="Choose an activity in Work to see why it runs and what it uses." action={onBack ? { label: 'Back to Work', onClick: onBack } : undefined} />
            ) : gone ? (
              <EmptyState icon={Activity} title="This activity is no longer in the history." description="It finished and was cleared by the retention settings." action={onBack ? { label: 'Back to Work', onClick: onBack } : undefined} />
            ) : live.loading && !detail ? (
              <DetailLoading />
            ) : live.error && !detail ? (
              <StatusPanel
                variant="alert"
                role="alert"
                headline="Couldn't load this activity"
                detail={`${live.error} Your work keeps running.`}
                action={
                  <Button size="sm" variant="secondary" onClick={live.refresh}>
                    <RefreshCw size={16} />
                    Retry
                  </Button>
                }
              />
            ) : detail ? (
              <DetailBody
                host={host}
                data={detail}
                narrow={narrow}
                onOpen={onOpen}
                onPreview={setRequest}
                onOpenHistory={() => onNavigate('history')}
                onChanged={live.refresh}
              />
            ) : null}
          </div>
          <StatusBar>
            {live.live && <StatusDot tone="accent" pulse />}
            <span>{activity ? `Live · ${activity.label}` : 'Activity'}</span>
          </StatusBar>
        </PageMain>
      </PageBody>
      <PreviewHost
        host={host}
        request={request}
        known={known}
        projects={projects}
        onClose={() => setRequest(null)}
        onSettled={live.refresh}
        onOpenHistory={() => onNavigate('history')}
        onOpenPolicies={() => onNavigate('policies')}
        onOpenAttention={() => onNavigate('attention')}
      />
    </PageShell>
  )
}
