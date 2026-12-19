import {
  BottomSheet,
  BottomSheetContent,
  BottomSheetDescription,
  BottomSheetTitle,
  Button,
  EmptyState,
  type Host,
  IconButton,
  SegmentedControl,
  Skeleton,
  StatusDot,
  StatusPanel,
} from '@iii-dev/console-ui'
import { formatBytes } from '@iii-dev/console-ui/format'
import { Activity, ChevronDown, ChevronRight, Info, List, Maximize2, Pause, Plus, Minus, Network, Play, RefreshCw } from '@iii-workers/icons'
import { useMemo, useState } from 'react'
import { glyphIcon } from './glyphs'
import { ancestorsOf, layoutMap, type PlacedEdge, relationEdge } from './layout'
import { useRelations } from './live'
import { ActivityMapSvg } from './map'
import { useIsPhone, useWidth } from './media'
import {
  actionWord,
  flatten,
  fromCloud,
  glyphOf,
  groupWork,
  pinsByActivity,
  queueEntries,
  rowActions,
  stateWord,
  toneOf,
  totalsOf,
  type Totals,
  type TreeNode,
  type WorkGroup,
} from './model'
import { NeedsYou, type QueueHandlers } from './queue'
import type { WorkSnapshot } from './api'
import type { ActivitySummary, PreviewRequest } from './types'
import { MapDrawing, PinMark } from './ui'

export type WorkMode = 'map' | 'list'

const TONE_DOT = { run: 'accent', wait: 'warn', fail: 'alert', queued: 'ink', unknown: 'ghost', done: 'ok', paused: 'warn' } as const

export function ToneDot({ activity }: { activity: Pick<ActivitySummary, 'observed_state'> }) {
  const tone = toneOf(activity)
  return <StatusDot tone={TONE_DOT[tone]} pulse={tone === 'wait'} />
}

export function totalsText(t: Totals): string {
  const parts = [`${t.count}`]
  if (t.hasCpu) parts.push(`${Math.round(t.cpu)}%`)
  if (t.hasRss) parts.push(formatBytes(t.rss))
  return parts.join(' · ')
}

export interface WorkActions {
  onOpen: (activityId: string) => void
  onPreview: (request: PreviewRequest) => void
}

/** What a selected node offers: its record, and its first capability as a command. */
function nodeAction(activity: ActivitySummary): string | null {
  return rowActions(activity)[0] ?? null
}

function previewFor(activity: ActivitySummary, action: string): PreviewRequest {
  return { action, target: { activity_id: activity.id }, title: activity.name }
}

function NodeCard({ activity, actions }: { activity: ActivitySummary; actions: WorkActions }) {
  const action = nodeAction(activity)
  return (
    <div className="cp-ui-float-b">
      <div className="cp-ui-hrow is-tight">
        <ToneDot activity={activity} />
        <b className="cp-ui-weight">{activity.label}</b>
        <span className="cp-ui-mono cp-ui-faint cp-ui-trunc">{activity.name}</span>
      </div>
      <div className="cp-ui-cts-inline">
        <span>
          <b>{activity.cpu_percent != null ? `${Math.round(activity.cpu_percent)}%` : '—'}</b> CPU
        </span>
        <span>
          <b>{activity.rss_bytes != null ? formatBytes(activity.rss_bytes) : '—'}</b> memory
        </span>
        {activity.ports?.[0] != null && <span className="cp-ui-mono">:{activity.ports[0]}</span>}
      </div>
      <div className="cp-ui-hrow">
        <Button size="sm" variant="primary" onClick={() => actions.onOpen(activity.id)}>
          Details
        </Button>
        {action && (
          <Button size="sm" variant="secondary" onClick={() => actions.onPreview(previewFor(activity, action))}>
            {actionWord(action)}
          </Button>
        )}
      </div>
    </div>
  )
}

const LEGEND: { tone: keyof typeof TONE_DOT; word: string }[] = [
  { tone: 'run', word: 'Running' },
  { tone: 'wait', word: 'Waiting' },
  { tone: 'fail', word: 'Failed' },
  { tone: 'queued', word: 'Queued' },
  { tone: 'unknown', word: 'Unknown' },
]

function MapPanel({
  host,
  groups,
  entries,
  selectedId,
  onSelect,
  mode,
  onMode,
  actions,
  blast,
  dim,
}: {
  host: Host
  groups: WorkGroup[]
  entries: ReturnType<typeof queueEntries>['shown']
  selectedId: string | null
  onSelect: (id: string | null) => void
  mode: WorkMode
  onMode: (mode: WorkMode) => void
  actions: WorkActions
  blast: null
  dim: boolean
}) {
  const layout = useMemo(() => layoutMap(groups.filter((g) => g.kind !== 'completed')), [groups])
  const { ref, width } = useWidth()
  const [zoom, setZoom] = useState(1)
  const phone = useIsPhone()
  const graph = useRelations(host, selectedId)
  const pins = useMemo(() => pinsByActivity(entries), [entries])
  const fit = Math.max(0.55, Math.min(1.15, (width - 8) / (layout.width + 20 || 1)))
  const scale = fit * zoom

  const lit = useMemo(() => {
    if (!selectedId) return undefined
    const set = new Set(ancestorsOf(layout, selectedId))
    for (const edge of graph?.edges ?? []) {
      if (edge.source_id === selectedId) set.add(edge.target_id)
      if (edge.target_id === selectedId) set.add(edge.source_id)
    }
    return set
  }, [layout, selectedId, graph])

  const relations = useMemo(() => {
    const out: PlacedEdge[] = []
    for (const edge of graph?.edges ?? []) {
      if (edge.relation !== 'uses' && edge.relation !== 'depends_on') continue
      const placed = relationEdge(layout, edge.source_id, edge.target_id, edge.relation === 'uses' ? 'uses' : 'depends')
      if (placed) out.push(placed)
    }
    return out
  }, [layout, graph])

  const selected = selectedId ? layout.byId.get(selectedId)?.activity : undefined
  const background = () =>
    actions.onPreview({ action: 'pause', target: { selector: 'background' }, title: 'background work' })
  const unused = () => actions.onPreview({ action: 'stop', target: { selector: 'unused' }, title: 'unused resources' })

  return (
    <div className={`cp-ui-mapw ${dim ? 'is-dim' : ''}`}>
      <div className="cp-ui-mapvp" ref={ref}>
        <div className="cp-ui-map-tl">
          <ModeSwitch mode={mode} onMode={onMode} />
        </div>
        <div className="cp-ui-map-tr">
          <IconButton label="Zoom in" size="sm" variant="ghost" onClick={() => setZoom((z) => Math.min(3, z * 1.25))}>
            <Plus size={16} />
          </IconButton>
          <IconButton label="Zoom out" size="sm" variant="ghost" onClick={() => setZoom((z) => Math.max(0.5, z / 1.25))}>
            <Minus size={16} />
          </IconButton>
          <IconButton label="Fit everything" size="sm" variant="ghost" onClick={() => setZoom(1)}>
            <Maximize2 size={16} />
          </IconButton>
        </div>
        <div className="cp-ui-mapscroll" tabIndex={-1}>
          <ActivityMapSvg
            layout={layout}
            label="Map of the work on this machine: projects as regions, activities as nodes, what started what as lines"
            selectedId={selectedId}
            onSelect={onSelect}
            pins={pins}
            blast={blast}
            lit={lit}
            relations={relations}
            scale={scale}
          />
        </div>
        {selected && !phone && (
          <div className="cp-ui-float" role="dialog" aria-label={selected.label}>
            <NodeCard activity={selected} actions={actions} />
          </div>
        )}
      </div>
      <div className="cp-ui-mapbar">
        {LEGEND.map((l) => (
          <span key={l.tone} className="cp-ui-lg cp-ui-not-phone">
            <StatusDot tone={TONE_DOT[l.tone]} />
            {l.word}
          </span>
        ))}
        <span className="cp-ui-lg cp-ui-not-phone">Ring CPU · size memory</span>
        <span className="cp-ui-sp" />
        <Button size="sm" variant="secondary" onClick={background}>
          <Pause size={16} />
          Pause background work
        </Button>
        <Button size="sm" variant="secondary" onClick={unused}>
          <RefreshCw size={16} />
          Review unused resources
        </Button>
      </div>
      {selected && phone && (
        <BottomSheet open onOpenChange={(open) => !open && onSelect(null)}>
          <BottomSheetContent>
            <BottomSheetTitle className="cp-ui-vh">{selected.label}</BottomSheetTitle>
            <BottomSheetDescription className="cp-ui-vh">{selected.name}</BottomSheetDescription>
            <NodeCard activity={selected} actions={actions} />
          </BottomSheetContent>
        </BottomSheet>
      )}
    </div>
  )
}

export function ModeSwitch({ mode, onMode }: { mode: WorkMode; onMode: (m: WorkMode) => void }) {
  return (
    <SegmentedControl<WorkMode>
      aria-label="Show as"
      variant="tabs"
      value={mode}
      onChange={onMode}
      options={[
        { value: 'map', label: 'Map', icon: <Network size={16} /> },
        { value: 'list', label: 'List', icon: <List size={16} /> },
      ]}
    />
  )
}

// --- the list (the secondary view) ------------------------------------------------

function TreeRow({
  node,
  depth,
  pin,
  open,
  onToggle,
  actions,
  selectedId,
  onSelect,
}: {
  node: TreeNode
  depth: number
  pin: ReturnType<typeof pinsByActivity>
  open: boolean
  onToggle: () => void
  actions: WorkActions
  selectedId: string | null
  onSelect: (id: string | null) => void
}) {
  const a = node.activity
  const Icon = glyphIcon(glyphOf(a.kind))
  const action = nodeAction(a)
  const pins = pin.get(a.id) ?? []
  return (
    <div
      className="cp-ui-tr"
      style={{ ['--d' as string]: depth }}
      role="treeitem"
      aria-level={depth + 1}
      aria-selected={selectedId === a.id}
      aria-expanded={node.children.length > 0 ? open : undefined}
      data-selected={selectedId === a.id ? '' : undefined}
    >
      {node.children.length > 0 ? (
        <IconButton label={open ? `Collapse ${a.name}` : `Expand ${a.name}`} size="xs" variant="ghost" onClick={onToggle}>
          {open ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
        </IconButton>
      ) : (
        <span className="cp-ui-cr" />
      )}
      <button type="button" className="cp-ui-trmain" onClick={() => onSelect(selectedId === a.id ? null : a.id)} onDoubleClick={() => actions.onOpen(a.id)}>
        <ToneDot activity={a} />
        <span className="cp-ui-gl">
          <Icon size={16} />
        </span>
        <span className="cp-ui-lb">{a.label}</span>
        <span className={`cp-ui-nm ${glyphOf(a.kind) === 'shell' ? 'is-mono' : ''}`}>{a.name}</span>
        {fromCloud(a) && <span className="cp-ui-from">From iii cloud</span>}
        {pins.map((entry) => (
          <PinMark key={entry.item.id} n={entry.pin} tone={entry.tone} />
        ))}
        <span className="cp-ui-mt cp-ui-mono">
          {[a.cpu_percent != null ? `${Math.round(a.cpu_percent)}%` : null, a.rss_bytes != null ? formatBytes(a.rss_bytes) : null, a.ports?.[0] != null ? `:${a.ports[0]}` : null]
            .filter(Boolean)
            .join(' · ') || stateWord(a.observed_state)}
        </span>
      </button>
      <div className="cp-ui-tr-a">
        <Button size="sm" variant="ghost" onClick={() => actions.onOpen(a.id)}>
          Details
        </Button>
        {action && (
          <Button size="sm" variant="ghost" onClick={() => actions.onPreview(previewFor(a, action))}>
            {actionWord(action)}
          </Button>
        )}
      </div>
    </div>
  )
}

function GroupPanel({
  group,
  pins,
  actions,
  selectedId,
  onSelect,
  startOpen,
}: {
  group: WorkGroup
  pins: ReturnType<typeof pinsByActivity>
  actions: WorkActions
  selectedId: string | null
  onSelect: (id: string | null) => void
  startOpen: boolean
}) {
  const [open, setOpen] = useState(startOpen)
  const [closed, setClosed] = useState<Set<string>>(new Set())
  const rows = useMemo(() => {
    const flat: { node: TreeNode; depth: number }[] = []
    const walk = (list: TreeNode[], depth: number) => {
      for (const node of list) {
        flat.push({ node, depth })
        if (!closed.has(node.activity.id)) walk(node.children, depth + 1)
      }
    }
    walk(group.roots, 0)
    return flat
  }, [group.roots, closed])
  return (
    <section className="cp-ui-pnl" aria-label={group.title}>
      <div className="cp-ui-pnl-h">
        <IconButton label={open ? `Collapse ${group.title}` : `Expand ${group.title}`} size="xs" variant="ghost" onClick={() => setOpen(!open)}>
          {open ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
        </IconButton>
        <span className="cp-ui-pnl-t">{group.title}</span>
        <span className="cp-ui-meta cp-ui-mono">{totalsText(group.totals)}</span>
        {group.kind === 'project' && group.projectId && (
          <Button
            className="cp-ui-sp"
            size="sm"
            variant="ghost"
            onClick={() => actions.onPreview({ action: 'stop', target: { project_id: group.projectId ?? '' }, title: group.title })}
          >
            Stop project
          </Button>
        )}
      </div>
      {open && (
        <div className="cp-ui-tree" role="tree" aria-label={group.title}>
          {rows.map(({ node, depth }) => (
            <TreeRow
              key={node.activity.id}
              node={node}
              depth={depth}
              pin={pins}
              open={!closed.has(node.activity.id)}
              onToggle={() =>
                setClosed((c) => {
                  const next = new Set(c)
                  if (next.has(node.activity.id)) next.delete(node.activity.id)
                  else next.add(node.activity.id)
                  return next
                })
              }
              actions={actions}
              selectedId={selectedId}
              onSelect={onSelect}
            />
          ))}
        </div>
      )}
    </section>
  )
}

function ListView({
  groups,
  entries,
  actions,
  selectedId,
  onSelect,
  mode,
  onMode,
}: {
  groups: WorkGroup[]
  entries: ReturnType<typeof queueEntries>['shown']
  actions: WorkActions
  selectedId: string | null
  onSelect: (id: string | null) => void
  mode: WorkMode
  onMode: (m: WorkMode) => void
}) {
  const pins = useMemo(() => pinsByActivity(entries), [entries])
  return (
    <div className="cp-ui-list">
      <div className="cp-ui-hrow">
        <ModeSwitch mode={mode} onMode={onMode} />
      </div>
      {groups.map((group) => (
        <GroupPanel
          key={group.id}
          group={group}
          pins={pins}
          actions={actions}
          selectedId={selectedId}
          onSelect={onSelect}
          startOpen={group.kind !== 'completed'}
        />
      ))}
      <div className="cp-ui-hrow">
        <Button size="sm" variant="secondary" onClick={() => actions.onPreview({ action: 'pause', target: { selector: 'background' }, title: 'background work' })}>
          <Pause size={16} />
          Pause background work
        </Button>
        <Button size="sm" variant="secondary" onClick={() => actions.onPreview({ action: 'stop', target: { selector: 'unused' }, title: 'unused resources' })}>
          <RefreshCw size={16} />
          Review unused resources
        </Button>
      </div>
    </div>
  )
}

// --- the view ---------------------------------------------------------------------

export function WorkSkeleton() {
  return (
    <div className="cp-ui-work" role="status" aria-label="Loading the work on this machine">
      <div className="cp-ui-hrow">
        <span className="iii-ui-eyebrow">Needs you</span>
        <Skeleton className="cp-ui-sk" style={{ width: 22, height: 20 }} />
      </div>
      <div className="cp-ui-q" aria-hidden="true">
        {[0, 1, 2].map((i) => (
          <div key={i} className="cp-ui-qc">
            <div className="cp-ui-qc-h">
              <Skeleton className="cp-ui-sk" style={{ width: 32, height: 32 }} />
              <div className="cp-ui-li-x">
                <Skeleton className="cp-ui-sk" style={{ width: '70%', height: 10 }} />
                <Skeleton className="cp-ui-sk" style={{ width: '50%' }} />
              </div>
            </div>
            <div className="cp-ui-qc-a">
              <Skeleton className="cp-ui-sk" style={{ width: 72, height: 28 }} />
            </div>
          </div>
        ))}
      </div>
      <div className="cp-ui-mapw">
        <div className="cp-ui-mapvp is-center">
          <div className="cp-ui-state">
            <MapDrawing kind="assembling" />
            <p>Building the map…</p>
          </div>
        </div>
      </div>
    </div>
  )
}

function WorkEmpty({ hasCompleted, onShowCompleted }: { hasCompleted: boolean; onShowCompleted: () => void }) {
  return (
    <div className="cp-ui-mapw">
      <div className="cp-ui-mapvp is-center">
        <div className="cp-ui-state">
          <MapDrawing kind="empty" />
          <EmptyState
            icon={Activity}
            title="Nothing is running"
            description="Nothing is running on this machine right now. Agent sessions, workflow runs, shell jobs and browser sessions show up here as they start."
            action={hasCompleted ? { label: 'Show recently completed', onClick: onShowCompleted } : undefined}
            compact
          />
        </div>
      </div>
    </div>
  )
}

export function WorkError({ message, onRetry }: { message: string; onRetry: () => void }) {
  return (
    <div className="cp-ui-mapw">
      <div className="cp-ui-mapvp is-center">
        <div className="cp-ui-state">
          <MapDrawing kind="broken" />
          <StatusPanel
            variant="alert"
            role="alert"
            icon={<Info size={16} />}
            headline="Couldn't load what's running"
            detail={`${message} Your work keeps running.`}
            action={
              <Button size="sm" variant="secondary" onClick={onRetry}>
                <RefreshCw size={16} />
                Retry
              </Button>
            }
          />
        </div>
      </div>
    </div>
  )
}

export function WorkView({
  host,
  snapshot,
  mode,
  onMode,
  selectedId,
  onSelect,
  actions,
  handlers,
  onOpenAttention,
  dim,
}: {
  host: Host
  snapshot: WorkSnapshot
  mode: WorkMode
  onMode: (m: WorkMode) => void
  selectedId: string | null
  onSelect: (id: string | null) => void
  actions: WorkActions
  handlers: QueueHandlers
  onOpenAttention: () => void
  dim: boolean
}) {
  const [showCompleted, setShowCompleted] = useState(false)
  const groups = useMemo(
    () => groupWork(snapshot.active, snapshot.completed, snapshot.projects),
    [snapshot.active, snapshot.completed, snapshot.projects],
  )
  const queue = useMemo(
    () => queueEntries(snapshot.attention, snapshot.active, 4),
    [snapshot.attention, snapshot.active],
  )
  const idle = snapshot.active.length === 0
  const visible = showCompleted || !idle ? groups : groups.filter((g) => g.kind !== 'completed')
  return (
    <div className={`cp-ui-work ${dim ? 'is-dim' : ''}`}>
      <NeedsYou
        shown={queue.shown}
        more={queue.more}
        total={snapshot.openAttention || snapshot.attention.length}
        handlers={handlers}
        onOpenAttention={onOpenAttention}
      />
      {idle && !showCompleted ? (
        <WorkEmpty hasCompleted={snapshot.completed.length > 0} onShowCompleted={() => setShowCompleted(true)} />
      ) : mode === 'map' && !idle ? (
        <MapPanel
          host={host}
          groups={visible}
          entries={queue.shown}
          selectedId={selectedId}
          onSelect={onSelect}
          mode={mode}
          onMode={onMode}
          actions={actions}
          blast={null}
          dim={dim}
        />
      ) : (
        <ListView groups={visible} entries={queue.shown} actions={actions} selectedId={selectedId} onSelect={onSelect} mode={mode} onMode={onMode} />
      )}
    </div>
  )
}

