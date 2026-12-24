/**
 * The record of one activity (work-B §6, empresa §1.8): status, resources, the lens from where it started,
 * the Message box, history and the footer's actions. `DetailPanel` is the side panel / drill-in the Work tab
 * places; `ActivityDetailPage` keeps the activity as its own pane.
 */

import {
  Breadcrumb,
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
import { formatBytes, formatRelative } from '@iii-dev/console-ui/format'
import { useContainerNarrow } from '@iii-dev/console-ui/hooks'
import { Activity, ArrowLeft, Check, ChevronDown, ChevronRight, Cloud, Eye, Link, Maximize2, MessageSquare, RefreshCw, RotateCcw, TriangleAlert, Unplug, X } from '@iii-workers/icons'
import { type ReactNode, useEffect, useMemo, useState } from 'react'
import { type DetailSnapshot, } from './api'
import { fetchOrigin } from './api-company'
import { PAGE_ID } from './chat-slots'
import { startedByOf } from './company'
import { useQuestion } from './confirm-view'
import { coresOf, coresText } from './cores'
import { Button, HeldNote, HeldProvider, useDown } from './held'
import { actsOnMachine, nameIn } from './model-work'
import { glyphIcon } from './glyphs'
import { Lens } from './lens'
import { useDetail, useRelations } from './live'
import { MessageBox } from './messagebox'
import {
  fromCloud,
  glyphOf,
  impactCounts,
  managedByIii,
  pathOf,
  rowActions,
  actionButton,
  didNotWord,
  stateWord,
  toneOf,
} from './model'
import {
  detailMood,
  finishedHeadline,
  messageBoxCopy,
  hasChat,
  hasMessageBox,
  lensOf,
  lensSentence,
  managementChip,
  mastNextRun,
  mastTime,
  mastWord,
  originAction,
  originChip,
  outsideDetailPanel,
  outsideFacts,
  outsideSentence,
  ownActivityId,
  ticketOf,
} from './model-detail'
import { outsideActions, outsideStatus } from './model-outside'
import { OutsideGlyph } from './outside'
import { PreviewHost } from './preview'
import { useResult } from './started'
import { FinalAnswer } from './started-view'
import type { ActivityDetail, ActivitySummary, Heavy, HistoryEntry, OriginLink, PreviewRequest, ProjectRow, UsagePoint } from './types'
import { DoneAlone } from './alone'
import { hhmm } from './dates'
import { CountTile, FactList, Sparkline } from './ui'
import { ToneDot } from './work'

const NOTHING: ReadonlySet<string> = new Set()
const NOBODY: ReadonlyMap<string, ActivitySummary> = new Map()
const NOT_FOUND = /not.?found|no such/i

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
            <div className="cp-ui-lane" role="img" aria-label={`${bars.length} state changes and ${commands.length} commands${activity.did_not ? `. ${didNotWord(activity.did_not.action)} since ${hhmm(activity.did_not.since)}` : ''}`}>
              {bars.map((b) => (
                <span key={b.key} className={`cp-ui-bar cp-ui-t-${b.tone}`} style={{ left: `${b.left}%`, width: `${b.width}%` }} />
              ))}
              {activity.did_not && <span className="cp-ui-lane-until" style={{ left: `${pct(activity.did_not.since)}%` }} />}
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

export function TechnicalDetails({ activity }: { activity: ActivityDetail }) {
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
      <button type="button" className="cp-ui-pnl-h is-fold" aria-expanded={open} onClick={() => setOpen(!open)}>
        {open ? <ChevronDown size={16} aria-hidden="true" /> : <ChevronRight size={16} aria-hidden="true" />}
        <span className="cp-ui-pnl-t">Technical details</span>
        <span className="cp-ui-meta">ids · provider · process</span>
      </button>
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
      <p className="cp-ui-meta">Following its path…</p>
      <div className="cp-ui-res3">
        {[0, 1, 2].map((i) => (
          <Skeleton key={i} className="cp-ui-sk is-tile" />
        ))}
      </div>
      <div className="cp-ui-dt-pills">
        {[0, 1, 2].map((i) => (
          <Skeleton key={i} className="cp-ui-sk" style={{ width: 160 - i * 24, height: 34, borderRadius: 999 }} />
        ))}
      </div>
    </div>
  )
}

/** What the integrator wires: where each origin link and "Open chat" go. */
export interface DetailHandlers {
  /** Open the conversation of an agent (host.chat.openConversation). */
  onOpenChat?: (activity: ActivityDetail) => void
  /** New work with this one's project and instruction already in it. */
  onRunAgain?: (activity: ActivityDetail) => void
  /** Follow an origin link: a url, or a page (kanban ticket, tmux pane) beside Activity. */
  onOpenLink?: (link: NonNullable<OriginLink['link']>) => void
  /** The name of an activity this Console already loaded (names the schedule an origin points at). */
  nameOf?: (id: string) => string | null
  /** `open` on an agent outside tmux. */
  onOpenTerminal?: (activity: ActivitySummary) => void
}

function ResourceTiles({ activity, usage, cpuCount, heavy }: { activity: ActivityDetail; usage: UsagePoint[]; cpuCount: number | null; heavy: Heavy | null }) {
  const cpu = usage.map((u) => u.cpu_percent ?? 0)
  const rss = usage.map((u) => (u.rss_bytes ?? 0) / 1048576)
  const port = activity.ports?.[0] ?? activity.local_port_targets?.[0]
  const cores = coresOf(heavy?.cpu_percent ?? activity.cpu_percent)
  const bytes = heavy?.rss_bytes ?? activity.rss_bytes
  return (
    <div className="cp-ui-res3">
      <div className={`cp-ui-rc ${heavy?.why === 'cpu' ? 'is-warn' : ''}`}>
        <span className="cp-ui-k">CPU</span>
        <span className="cp-ui-v">{cores != null ? coresText(cores) : '—'}</span>
        <Sparkline values={cpu} label="CPU over the last readings" width={96} />
        {cores != null && cpuCount != null && <span className="cp-ui-meta">{`of ${cpuCount} cores`}</span>}
      </div>
      <div className={`cp-ui-rc ${heavy?.why === 'memory' ? 'is-warn' : ''}`}>
        <span className="cp-ui-k">Memory</span>
        <span className="cp-ui-v">{bytes != null ? formatBytes(bytes) : '—'}</span>
        <Sparkline values={rss} label="Memory over the last readings" width={96} />
      </div>
      <div className="cp-ui-rc">
        <span className="cp-ui-k">Listens on</span>
        <span className="cp-ui-v cp-ui-mono">{port != null ? `:${port}` : 'Nothing'}</span>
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

/** The actions of the detail's footer: the capability buttons, Open chat, Keep, Adopt. */
export function detailActions(activity: ActivityDetail, orphan: boolean): string[] {
  return rowActions(activity).filter((a) => a !== 'restart' || activity.observed_state === 'failed' || orphan === false)
}

function DetailBody({
  host,
  data,
  narrow,
  cpuCount,
  heavy,
  handlers,
  onOpen,
  onPreview,
  onOpenHistory,
  onChanged,
  line,
}: {
  host: Host
  data: DetailSnapshot
  narrow: boolean
  cpuCount: number | null
  heavy: Heavy | null
  handlers: DetailHandlers
  onOpen: (id: string) => void
  onPreview: (request: PreviewRequest) => void
  onOpenHistory: () => void
  onChanged: () => void
  /** The question in one line, in the place of the actions. */
  line: ReactNode | null
}) {
  const { explain } = data
  const activity = data.get.activity
  const tone = toneOf(activity)
  const graph = useRelations(host, activity.id)
  const lens = useMemo(() => lensOf(activity, explain, graph), [activity, explain, graph])
  const [origin, setOrigin] = useState<OriginLink | null>(null)
  useEffect(() => {
    let stale = false
    setOrigin(null)
    fetchOrigin(host.iii, activity.id).then((o) => !stale && setOrigin(o))
    return () => {
      stale = true
    }
  }, [host, activity.id, activity.cp_rev])
  const orphan = data.get.attention.find((a) => a.kind === 'orphan')
  const mood = detailMood(activity)
  // An agent that finished leaves an answer: it comes first, and what it was doing goes.
  const finishedAgent = mood === 'finished' && hasChat(activity)
  const answer = useResult(host, finishedAgent ? activity.id : null, activity.cp_rev)
  const answered = finishedAgent && (answer.loading || answer.result != null)
  const ended = answered && activity.observed_state === 'completed' && !activity.unfinished
  const outside = mood === 'outside' || mood === 'outside_ended'
  const managed = managedByIii(activity)
  const parentStep = lens.steps[lens.steps.length - 1]
  const parent = parentStep ? { kind: parentStep.kind, name: parentStep.name } : null
  const port = activity.ports?.[0] ?? null
  const ticket = ticketOf(lens)
  // What runs outside iii has no origin to open and no "From" chip: the chips already say Outside iii or Docker.
  const outsideRow = detailMood(activity) === 'outside' || detailMood(activity) === 'outside_ended'
  const link = outsideRow ? null : originAction(origin, ticket?.key)
  const chip = outsideRow ? null : originChip(activity.started_from)
  const impact = impactCounts(explain)
  const nextRunWord = mastNextRun(activity, Date.now())
  // An origin that points at a schedule of this Console is named by that schedule.
  const scheduleId = ownActivityId(origin?.link, PAGE_ID)
  const originName = scheduleId ? (handlers.nameOf?.(scheduleId) ?? null) : null
  const sentence = outside ? outsideSentence(activity, formatRelative(activity.started_at ?? Number.NaN)) : lensSentence(activity, lens, parent, port)
  const agoFinished = formatRelative(activity.finished_at ?? activity.last_seen_at ?? Number.NaN)
  const time = mastTime(activity)
  const messageCopy = messageBoxCopy(activity)
  const outsidePanel = outside ? outsideDetailPanel(activity) : null
  const outsideRows = outside ? outsideFacts(activity) : []
  return (
    <div className="cp-ui-dt-body">
      {!ended && (
        <div className="cp-ui-hrow cp-ui-mast">
          {outside ? <StatusDot tone={outsideStatus(activity as ActivitySummary, activity.attention_count > 0).tone} pulse={outsideStatus(activity as ActivitySummary, activity.attention_count > 0).pulse} /> : <ToneDot activity={activity} />}
          <span className="cp-ui-dt-word">{outside ? outsideStatus(activity as ActivitySummary, activity.attention_count > 0).word : mastWord(activity)}</span>
          {outside && outsideStatus(activity as ActivitySummary, false).detail && <span className="cp-ui-meta">{`· ${outsideStatus(activity as ActivitySummary, false).detail}`}</span>}
          {nextRunWord ? (
            <span className="cp-ui-meta">{`· ${nextRunWord}`}</span>
          ) : activity.did_not ? (
            <span className="cp-ui-meta">{`· asked at ${hhmm(activity.did_not.since)}, still ${stateWord(activity.observed_state).toLowerCase()}`}</span>
          ) : (
            time && <span className="cp-ui-meta">{`· ${time}`}</span>
          )}
          <span className="cp-ui-sp cp-ui-hrow is-tight">
            <Chip>{managementChip(activity)}</Chip>
            {explain.activity.project.id && <Chip>{explain.activity.project.name ?? explain.activity.project.id}</Chip>}
            {chip && <Chip>{chip}</Chip>}
            {fromCloud(activity) && !chip && (
              <Chip>
                <Cloud size={16} />
                From iii cloud
              </Chip>
            )}
            {orphan && <Chip tone="warning">Orphan</Chip>}
          </span>
        </div>
      )}

      {answered && <FinalAnswer result={answer.result} by={startedByOf(activity, null)?.narrow ?? null} deployedAs={activity.deployed_as} />}
      {mood === 'finished' && !answered && (
        <StatusPanel variant="info" headline={finishedHeadline(agoFinished)} detail="This is how it ended. It is in History, and gone from the tree." />
      )}
      {mood === 'disconnected' && (
        <StatusPanel variant="warn" icon={<Unplug size={16} />} headline="Can't see this right now" detail="Its worker disconnected. This is what iii knew when it last heard from it." />
      )}
      {outsidePanel && (
        <StatusPanel
          variant="info"
          icon={<OutsideGlyph />}
          headline={outsidePanel.headline}
          detail={outsidePanel.detail}
          action={
            mood === 'outside_ended' ? (
              <Button size="sm" variant="secondary" onClick={onOpenHistory}>
                Open History
              </Button>
            ) : undefined
          }
        />
      )}
      {outsideRows.length > 0 && <FactList rows={outsideRows} />}
      {mood === 'observed' && (
        <StatusPanel
          variant="info"
          icon={<Eye size={16} />}
          headline="Watched"
          detail="iii can see this but doesn't manage it. Adopt it to be able to stop it from here."
          action={
            <Button acts size="sm" variant="secondary" onClick={() => onPreview({ action: 'adopt', target: { activity_id: activity.id }, title: activity.name, from: 'detail' })}>
              Adopt
            </Button>
          }
        />
      )}

      <DoneAlone alone={data.alone} agent={hasChat(activity)} narrow={narrow} />

      {!answered && (
        <>
          <div className={mood === 'disconnected' ? 'cp-ui-dim' : undefined}>
            <ResourceTiles activity={activity} usage={data.usage} cpuCount={cpuCount} heavy={heavy} />
          </div>

          <section className="cp-ui-dt-sec" aria-label="Started by">
            <div className="cp-ui-dt-sh">
              <span className="iii-ui-eyebrow">Started by</span>
              {link && (
                <Button className="cp-ui-sp" size="sm" variant="ghost" onClick={() => handlers.onOpenLink?.(link.link)}>
                  {link.word}
                </Button>
              )}
            </div>
            <Lens lens={lens} onOpen={onOpen} originName={originName} label={`The path from where it started to ${activity.name}`} />
            <p className="cp-ui-reason">{sentence}</p>
          </section>
        </>
      )}

      {hasMessageBox(activity) && (
        <MessageBox
          host={host}
          activityId={activity.id}
          name={activity.label}
          openLabel={messageCopy.openLabel}
          note={messageCopy.note}
          onOpen={
            messageCopy.open === 'pane'
              ? link && handlers.onOpenLink
                ? () => handlers.onOpenLink?.(link.link)
                : undefined
              : handlers.onOpenChat
                ? () => handlers.onOpenChat?.(activity)
                : undefined
          }
        />
      )}

      {managed && mood === 'live' && explain.stop_impact.length > 0 && (
        <section className="cp-ui-dt-sec" aria-label="If you stop it">
          <span className="iii-ui-eyebrow">If you stop it</span>
          <div className="cp-ui-cts is-three" role="group" aria-label="If you stop it">
            <CountTile tone="stop" icon={<X size={16} />} n={impact.stopsToo} word="stops too" />
            <CountTile tone="aff" icon={<TriangleAlert size={16} />} n={impact.losesTarget} word="loses its target" />
            <CountTile tone="keep" icon={<Link size={16} />} n={impact.keptShared} word="kept, shared" />
          </div>
        </section>
      )}

      <HistoryLane entries={data.history} activity={activity} onOpenHistory={onOpenHistory} />
      <TechnicalDetails activity={activity} />
      {orphan && <span className="cp-ui-vh">{tone}</span>}
      {line ? <div className="cp-ui-dt-foot">{line}</div> : <DetailFooter mood={mood} host={host} activity={activity} orphan={orphan ?? null} answered={answered} narrow={narrow} handlers={handlers} onPreview={onPreview} onChanged={onChanged} />}
    </div>
  )
}

function DetailFooter({
  mood,
  host,
  activity,
  orphan,
  answered,
  narrow,
  handlers,
  onPreview,
  onChanged,
}: {
  mood: ReturnType<typeof detailMood>
  host: Host
  activity: ActivityDetail
  orphan: { id: string } | null
  /** Its answer is what the panel shows: reading on and asking again come first. */
  answered: boolean
  narrow: boolean
  handlers: DetailHandlers
  onPreview: (request: PreviewRequest) => void
  onChanged: () => void
}) {
  // What finished has nothing left to pause or stop.
  const actions = detailActions(activity, orphan != null).filter((a) => !answered || a === 'restart')
  const size = narrow ? 'md' : 'sm'
  if (mood === 'outside' || mood === 'outside_ended') {
    const asked = outsideActions(activity as ActivitySummary)
    const port = activity.ports?.[0]
    return (
      <footer className={`cp-ui-dt-foot ${narrow ? 'is-bar' : ''}`}>
        {asked.map((o, i) => (
          <Button
            acts={actsOnMachine(o.id)}
            key={o.id}
            size={size}
            variant={i === 0 && o.id !== 'stop' ? 'secondary' : 'ghost'}
            onClick={() => {
              if (o.id === 'open_terminal') handlers.onOpenTerminal?.(activity as ActivitySummary)
              else if (o.id === 'open_port' && port != null) window.open(`http://localhost:${port}`, '_blank', 'noopener')
              else onPreview({ action: o.id, target: { activity_id: activity.id }, title: activity.name, from: 'detail' })
            }}
          >
            {o.id === 'open_port' && port != null ? `Open :${port}` : o.label}
          </Button>
        ))}
      </footer>
    )
  }
  const chat = hasChat(activity) && handlers.onOpenChat && (
    <Button size={size} variant={answered ? 'primary' : 'secondary'} onClick={() => handlers.onOpenChat?.(activity)}>
      <MessageSquare size={16} />
      Open chat
    </Button>
  )
  return (
    <footer className={`cp-ui-dt-foot ${narrow ? 'is-bar' : ''}`}>
      {answered && (
        <>
          {chat}
          {handlers.onRunAgain && (
            <Button size={size} variant="secondary" onClick={() => handlers.onRunAgain?.(activity)}>
              <RotateCcw size={16} />
              Run again
            </Button>
          )}
        </>
      )}
      {actions.map((action) => (
        <Button acts key={action} size={size} variant="secondary" onClick={() => onPreview({ action, target: { activity_id: activity.id }, title: activity.name, from: 'detail' })}>
          {actionButton(action)}
        </Button>
      ))}
      {orphan && (
        <Button
          acts
          size={size}
          variant="secondary"
          onClick={async () => {
            await host.iii.call('control-plane::attention::respond', { item_id: orphan.id, action_id: 'keep' }).catch(() => undefined)
            onChanged()
          }}
        >
          Keep
        </Button>
      )}
      {!answered && chat}
    </footer>
  )
}

/** The crumbs of the narrow drill-in: "Work / Project A / Workflow run / Step name / Shell job". */
export function detailCrumbs(
  data: DetailSnapshot,
  onBack: () => void,
  onOpen: (id: string) => void,
): { label: string; onClick?: () => void; key: string }[] {
  const path = pathOf(data.explain)
  const crumbs: { label: string; onClick?: () => void; key: string }[] = [{ label: 'Work', onClick: onBack, key: 'work' }]
  const project = data.explain.activity.project.name
  if (project) crumbs.push({ label: project, onClick: onBack, key: 'project' })
  path.forEach((p, i) => {
    const last = i === path.length - 1
    crumbs.push({ label: p.name, onClick: last ? undefined : () => onOpen(p.id), key: p.id })
  })
  return crumbs
}

/**
 * The detail as the Work tab places it (work-B §6).
 *
 * Props:
 *   host, activityId        what to show
 *   layout                  'side' (an aside, 400 wide, in a pane of 1000 or more) or 'drill' (replaces the list)
 *   onClose                 close details (side) / Back (drill)
 *   onOpen(id)              open another activity (a pill, a crumb)
 *   onNavigate(view)        History, Policies, Attention
 *   onPreview(request)      Stop/Pause/Restart/Adopt ask the page, which answers with `line` or its panel
 *   onMaximize()            "Open in its own pane" (side only)
 *   cpuCount                `resources::summary.machine.cpu_count`, for "of n cores"
 *   onOpenChat, onOpenLink  see DetailHandlers
 */
export function DetailPanel({
  host,
  activityId,
  layout,
  onClose,
  onOpen,
  onNavigate,
  onPreview,
  onMaximize,
  cpuCount = null,
  heavy = null,
  onOpenChat,
  onRunAgain,
  onOpenLink,
  nameOf,
  onOpenTerminal,
  line,
}: {
  host: Host
  activityId: string
  layout: 'side' | 'drill'
  onClose: () => void
  onOpen: (id: string) => void
  onNavigate: (view: 'work' | 'attention' | 'resources' | 'history' | 'policies' | 'sharing') => void
  onPreview: (request: PreviewRequest) => void
  line: ReactNode | null
  onMaximize?: () => void
  cpuCount?: number | null
  heavy?: Heavy | null
} & DetailHandlers) {
  const live = useDetail(host, activityId)
  const detail = live.data
  const activity = detail?.get.activity
  const Icon = activity ? kindGlyph(activity.kind) : Activity
  const drill = layout === 'drill'
  const gone = live.error != null && NOT_FOUND.test(live.error)
  const passed = activity?.observed_state === 'completed'
  const tile = (
    <span className={`cp-det-i ${passed ? 'is-ok' : ''}`} role="img" aria-label={`${activity?.label ?? 'Activity'}${passed ? ', finished' : ''}`} title={activity?.label}>
      {passed ? <Check size={16} /> : <Icon size={16} />}
    </span>
  )
  return (
    <aside className={`cp-ui-dt ${drill ? 'is-drill' : 'is-side'}`} aria-label="Activity details">
      {drill ? (
        <div className="cp-ui-dt-bar">
          <Button size="md" variant="ghost" onClick={onClose}>
            <ArrowLeft size={16} />
            Work
          </Button>
          {detail && pathOf(detail.explain).length > 1 && <Breadcrumb items={detailCrumbs(detail, onClose, onOpen)} aria-label="Where it is" />}
        </div>
      ) : (
        <header className="cp-det-h">
          {tile}
          <h3 className="cp-ui-trunc">{activity ? nameIn(activity as ActivitySummary, NOBODY) : 'Activity'}</h3>
          {onMaximize && (
            <IconButton label="Open in its own pane" size="sm" variant="ghost" onClick={onMaximize}>
              <Maximize2 size={16} />
            </IconButton>
          )}
          <IconButton label="Close details" size="sm" variant="ghost" onClick={onClose}>
            <X size={16} />
          </IconButton>
        </header>
      )}
      {drill && activity && (
        <h2 className="cp-ui-dt-h2">
          {tile}
          {nameIn(activity as ActivitySummary, NOBODY)}
        </h2>
      )}
      <div className="cp-ui-dt-scroll">
        {gone ? (
          <EmptyState icon={Activity} title="This activity is no longer in the history." description="It finished and was cleared by the retention settings." compact />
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
            narrow={drill}
            cpuCount={cpuCount}
            heavy={heavy}
            handlers={{ onOpenChat, onRunAgain, onOpenLink, nameOf, onOpenTerminal }}
            onOpen={onOpen}
            onPreview={onPreview}
            line={line}
            onOpenHistory={() => onNavigate('history')}
            onChanged={live.refresh}
          />
        ) : null}
      </div>
    </aside>
  )
}

function kindGlyph(kind: string) {
  return glyphIcon(glyphOf(kind))
}

/** The pane: one activity as its own page. Same body and footer as the panel. */
export function ActivityDetailPage({
  host,
  activityId,
  onBack,
  onOpen,
  onNavigate,
  pane,
  cpuCount = null,
  heavy = null,
  onOpenChat,
  onRunAgain,
  onOpenLink,
  nameOf,
}: {
  host: Host
  activityId: string | null
  onBack?: () => void
  onOpen: (id: string) => void
  onNavigate: (view: 'work' | 'attention' | 'resources' | 'history' | 'policies' | 'sharing') => void
  pane: Pick<PageRenderProps, 'onRequestClose' | 'panelSide'>
  cpuCount?: number | null
  heavy?: Heavy | null
} & DetailHandlers) {
  const live = useDetail(host, activityId)
  const { ref, narrow } = useContainerNarrow({ below: 720 })
  const detail = live.data
  const activity: ActivitySummary | ActivityDetail | undefined = detail?.get.activity
  const Icon = activity ? glyphIcon(glyphOf(activity.kind)) : Activity
  const rows = useMemo(() => (activity ? [activity as ActivitySummary] : []), [activity])
  const question = useQuestion({
    host,
    active: rows,
    unused: NOTHING,
    phone: narrow,
    onSettled: live.refresh,
    onOpenHistory: () => onNavigate('history'),
    onOpenPolicies: () => onNavigate('policies'),
    onOpenAttention: () => onNavigate('attention'),
  })
  const [projects, setProjects] = useState<ProjectRow[]>([])
  useEffect(() => {
    host.iii
      .call<{ projects: ProjectRow[] }>('control-plane::projects::list', {})
      .then((r) => setProjects(r.projects ?? []))
      .catch(() => {})
  }, [host])
  const gone = live.error != null && NOT_FOUND.test(live.error)
  const down = useDown(host)

  const header = (
    <PageHeader
      icon={<Icon />}
      title={activity?.label ?? (gone ? 'Activity' : '')}
      description={activity ? <span className="cp-ui-mono">{activity.name}</span> : undefined}
      onClose={pane.onRequestClose}
      actions={
        onBack ? (
          <IconButton label="Back to Work" size="sm" variant="ghost" onClick={onBack}>
            <ArrowLeft size={16} />
          </IconButton>
        ) : undefined
      }
    />
  )

  return (
    <HeldProvider held={down}>
      <PageShell>
        {header}
        <PageBody side={pane.panelSide}>
          <PageMain>
            <div className={`cp-ui-pane ${down ? 'is-held' : ''}`} ref={ref}>
              {down && <HeldNote />}
              {question.done}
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
                  cpuCount={cpuCount}
                  heavy={heavy}
                  handlers={{ onOpenChat, onRunAgain, onOpenLink, nameOf }}
                  onOpen={onOpen}
                  onPreview={question.ask}
                  line={question.request?.target.activity_id === activityId ? question.line : null}
                  onOpenHistory={() => onNavigate('history')}
                  onChanged={live.refresh}
                />
              ) : null}
            </div>
            <StatusBar>
              {live.live && <StatusDot tone="accent" pulse />}
              <span>{activity ? `${down ? 'Reconnecting…' : 'Live'} · ${activity.label}` : 'Activity'}</span>
            </StatusBar>
          </PageMain>
        </PageBody>
        <PreviewHost
          request={question.panel ? question.request : null}
          controls={question.controls}
          found={question.found}
          known={question.known}
          projects={projects}
          onClose={() => question.ask(null)}
          onOpenHistory={() => onNavigate('history')}
          onOpenPolicies={() => onNavigate('policies')}
          onOpenAttention={() => onNavigate('attention')}
        />
      </PageShell>
    </HeldProvider>
  )
}
