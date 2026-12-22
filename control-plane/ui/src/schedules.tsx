/**
 * The Schedules lens (review 2.4): each schedule with its day as a lane, when it runs next, how the last run went
 * and who owns it; and the detail of one. Read from the cron worker.
 */

import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  EmptyState,
  type Host,
  IconButton,
  Input,
  ShadcnTextarea,
  Skeleton,
  StatusPanel,
} from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { ArrowLeft, ArrowRight, Bot, CalendarClock, ChevronDown, ChevronRight, CircleStop, Clock, Ellipsis, LoaderCircle, MessageSquare, Pause, Pencil, Play, SearchX, Server, User, Workflow, X, Zap } from '@iii-workers/icons'
import { type ReactNode, useCallback, useEffect, useMemo, useState } from 'react'
import { type Live, useRead } from './live'
import { projectLetter } from './company'
import {
  agoOf,
  type CronRun,
  dayOf,
  doesOf,
  type Every,
  everyFrom,
  expressionOf,
  housekeepingLane,
  type Lane,
  LANE_FIRES,
  laneOf,
  lastOf,
  nextOf,
  ownerOf,
  phraseOf,
  runAt,
  runBars,
  runStarted,
  scheduleName,
  type ScheduleFires,
  type ScheduleRow,
  type Schedules,
  type ScheduleSort,
  sortSchedules,
  splitHousekeeping,
  startsOf,
  tookOf,
  toneOfRun,
  wentOf,
  whenOf,
} from './schedules-model'
import type { ActivitySummary, ListResponse, PreviewRequest } from './types'
import { EveryPicker, NextDays, viewerZone } from './when'

export const SCHEDULE_EVENTS = ['cron::on-run', 'cron::on-schedule-changed'] as const

/** The schedules and their day, read again when one runs or changes, and when the day does. */
export function useSchedules(host: Host): Live<Schedules> {
  const read = useCallback(async (): Promise<Schedules> => {
    const at = Date.now()
    const day = dayOf(at)
    const viewer_timezone = viewerZone()
    const [list, fires] = await Promise.all([
      host.iii.call<{ schedules: ScheduleRow[] }>('cron::schedules::list', { viewer_timezone }),
      host.iii.call<{ schedules: ScheduleFires[] }>('cron::schedules::fires', { ...day, viewer_timezone, max_per_schedule: LANE_FIRES }).catch(() => null),
    ])
    return { rows: list.schedules, fires: new Map((fires?.schedules ?? []).map((f) => [f.id, f])), day, at }
  }, [host])
  const live = useRead(host, 'schedules', read, SCHEDULE_EVENTS)
  const { data, refresh } = live
  const now = useMinute()
  useEffect(() => {
    if (data && now >= data.day.to) refresh()
  }, [data, now, refresh])
  return live
}

/** The clock of the lanes: a minute at a time. */
export function useMinute(): number {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 30_000)
    return () => clearInterval(t)
  }, [])
  return now
}

/** A schedule and its activity are the same thing twice: the id of one ends with the id of the other. */
const isItsActivity = (row: Pick<ScheduleRow, 'id'>, a: ActivitySummary) => a.provider === 'cron' && a.id.endsWith(`:schedule:${row.id}`)

const activityOf = (row: Pick<ScheduleRow, 'id'>, activities: readonly ActivitySummary[]): ActivitySummary | null => activities.find((a) => isItsActivity(row, a)) ?? null

export const scheduleOf = (activity: ActivitySummary | null, rows: readonly ScheduleRow[] | undefined): ScheduleRow | null => (activity && rows?.find((row) => isItsActivity(row, activity))) ?? null

const STARTS_ICON = { agent: Bot, workflow: Workflow, function: Zap } as const
const OWNER_ICON = { you: User, worker: Server, chat: MessageSquare } as const

function DayLane({ lane }: { lane: Lane }) {
  return (
    <span className={`cp-day ${lane.off ? 'is-off' : ''}`} role="img" aria-label={lane.label} title={lane.label}>
      {lane.marks.map((m, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: two runs can share a minute
        <i key={i} className={`is-${m.kind} ${m.small ? 'is-small' : ''}`} style={{ ['--x' as string]: `${m.x}%` }} />
      ))}
      <b style={{ ['--x' as string]: `${lane.now}%` }} />
    </span>
  )
}

const Axis = () => (
  <span className="cp-day-ax" aria-hidden="true">
    {['00', '06', '12', '18', '24'].map((h) => (
      <span key={h}>{h}</span>
    ))}
  </span>
)

/** What the question about a schedule says before it runs, pauses or stops. */
function askFor(action: string, row: ScheduleRow, activity: ActivitySummary, project: string | null, from: 'row' | 'detail'): PreviewRequest {
  const what = { agent: 'an agent', workflow: 'a workflow', function: doesOf(row).word }[startsOf(row)]
  const note = action === 'run' ? `Starts ${what}${project ? ` in ${project}` : ''}` : undefined
  return { action, target: { activity_id: activity.id }, title: scheduleName(row).name, from, note }
}

export interface SchedulesProps {
  data: Live<Schedules>
  activities: readonly ActivitySummary[]
  projectName: (id: string | null) => string | null
  project: string | null
  search: string
  sort: ScheduleSort
  selectedId: string | null
  onSelect: (activityId: string | null) => void
  onAsk: (request: PreviewRequest) => void
  onOpenConversation: (sessionId: string) => void
  onNewWork: () => void
  onClear: () => void
  line: { id: string; node: ReactNode } | null
  narrow: boolean
  /** The detail is open beside: only the name, the day and the next run. */
  tight: boolean
}

export function SchedulesView(props: SchedulesProps) {
  const { data, activities, project, search, sort, narrow, tight } = props
  const now = useMinute()
  const [openInternal, setOpenInternal] = useState(false)
  const all = data.data
  if (!all)
    return data.error ? (
      <SchedulesError message={data.error} onRetry={data.refresh} />
    ) : (
      <section className="cp-wk-panel cp-sc" role="status" aria-label="Loading the schedules">
        {[0, 1, 2].map((i) => (
          <div key={i} className="cp-sc-row is-loading">
            <Skeleton className="cp-ui-sk" style={{ width: 36, height: 36 }} />
            <Skeleton className="cp-ui-sk" style={{ width: 160, height: 14 }} />
            <Skeleton className="cp-ui-sk" style={{ width: '100%', height: 28 }} />
          </div>
        ))}
      </section>
    )
  const viewer = viewerZone()
  const q = search.trim().toLowerCase()
  const keep = (r: ScheduleRow) =>
    (!project || activityOf(r, activities)?.project_id === project) &&
    (!q || [scheduleName(r).name, doesOf(r).word, phraseOf(r, now, viewer), ownerOf(r).word].some((w) => w.toLowerCase().includes(q)))
  const { rows, internal } = splitHousekeeping(sortSchedules(all.rows.filter(keep), sort))
  if (rows.length + internal.length === 0) {
    const none = all.rows.length === 0
    return (
      <section className="cp-wk-panel">
        <EmptyState
          icon={none ? CalendarClock : SearchX}
          title={none ? 'Nothing is scheduled' : 'No schedule matches'}
          description={none ? 'Work can run every day, or on one day of the week. Choose Every… in New work and it shows up here.' : 'No schedule has these words or this project.'}
          action={none ? { label: 'New work', onClick: props.onNewWork } : { label: 'Clear filters', onClick: props.onClear }}
          compact
        />
      </section>
    )
  }
  const cls = `cp-sc ${narrow ? 'is-narrow' : tight ? 'is-tight' : ''}`
  return (
    <section className={`cp-wk-panel ${cls}`} aria-label="Schedules">
      {data.error && <StatusPanel variant="warn" headline="These may be old" detail={`The cron worker did not answer: ${data.error}`} />}
      {!narrow && (
        <div className="cp-sc-head" aria-hidden="true">
          <span />
          <span>Schedule</span>
          <Axis />
          <span>Next</span>
          {!tight && (
            <>
              <span>Last run</span>
              <span>Owner</span>
              <span />
            </>
          )}
        </div>
      )}
      <ul>
        {rows.map((row) => (
          <Row key={row.id} row={row} all={all} now={now} viewer={viewer} {...props} />
        ))}
        {internal.length > 0 && (
          <li>
            <button type="button" className="cp-sc-row is-fold" aria-expanded={openInternal} onClick={() => setOpenInternal(!openInternal)}>
              <span className="cp-sc-i is-bare">{openInternal ? <ChevronDown size={16} /> : <ChevronRight size={16} />}</span>
              <span className="cp-sc-n">
                <span>{`Worker housekeeping · ${internal.length}`}</span>
              </span>
              {!narrow && (
                <>
                  <DayLane lane={housekeepingLane(internal, all.fires, all.day, now)} />
                  <span className="cp-ui-faint">{nextOf({ enabled: true, origin: 'code', next_at: Math.min(...internal.map((r) => r.next_at ?? Number.POSITIVE_INFINITY)) }, now).word}</span>
                </>
              )}
            </button>
          </li>
        )}
        {openInternal && internal.map((row) => <Row key={row.id} row={row} all={all} now={now} viewer={viewer} {...props} />)}
      </ul>
    </section>
  )
}

function SchedulesError({ message, onRetry }: { message: string; onRetry: () => void }) {
  const missing = /not.?found|not registered|no worker/i.test(message)
  return (
    <section className="cp-wk-panel">
      <EmptyState
        icon={CalendarClock}
        title={missing ? 'The cron worker is not on this engine' : "Couldn't load the schedules"}
        description={missing ? 'It runs work on a schedule. Add it, and every schedule of this machine shows up here.' : `${message} What is scheduled still runs.`}
        action={{ label: 'Try again', onClick: onRetry }}
        compact
      />
    </section>
  )
}

function LastRun({ row, fires, now, quiet }: { row: ScheduleRow; fires: ScheduleFires | undefined; now: number; quiet?: boolean }) {
  const last = lastOf(row, fires, now)
  if (!last) return quiet ? null : <span className="cp-ui-faint">Not yet</span>
  const ago = last.at != null ? agoOf(last.at, now) : null
  return (
    <span className="cp-sc-c" title={row.last?.error}>
      <i className={`cp-sc-dot is-${last.tone} ${row.enabled ? '' : 'is-hollow'}`} aria-hidden={quiet ? undefined : true} role={quiet ? 'img' : undefined} aria-label={quiet ? `Last run: ${last.word}` : undefined} />
      {!quiet && (
        <>
          {last.word}
          {ago && <span className="cp-ui-faint">{ago}</span>}
        </>
      )}
    </span>
  )
}

function Row({ row, all, now, viewer, activities, projectName, selectedId, onSelect, onAsk, onOpenConversation, line, narrow, tight }: SchedulesProps & { row: ScheduleRow; all: Schedules; now: number; viewer: string }) {
  const activity = activityOf(row, activities)
  const fires = all.fires.get(row.id)
  const Icon = STARTS_ICON[startsOf(row)]
  const name = scheduleName(row)
  const owner = ownerOf(row)
  const Owner = OWNER_ICON[owner.kind]
  const next = nextOf(row, now)
  const can = (action: string) => activity?.capabilities.includes(action) ?? false
  const project = projectName(activity?.project_id ?? null)
  const ask = (action: string) => activity && onAsk(askFor(action, row, activity, project, 'row'))
  if (activity && line?.id === activity.id) return <li className="cp-sc-line">{line.node}</li>
  const selected = activity != null && selectedId === activity.id
  const menu = (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <IconButton label={`More actions for ${name.name}`} size={narrow ? 'touch' : 'sm'} variant="ghost">
          <Ellipsis size={16} />
        </IconButton>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {activity && <DropdownMenuItem onSelect={() => onSelect(activity.id)}>Open details</DropdownMenuItem>}
        {can('run') && <DropdownMenuItem onSelect={() => ask('run')}>Run now</DropdownMenuItem>}
        {can('pause') && <DropdownMenuItem onSelect={() => ask('pause')}>Pause</DropdownMenuItem>}
        {can('resume') && <DropdownMenuItem onSelect={() => ask('resume')}>Resume</DropdownMenuItem>}
        {row.owner.session_id && <DropdownMenuItem onSelect={() => onOpenConversation(row.owner.session_id as string)}>Open its chat</DropdownMenuItem>}
        {row.target && 'function_id' in row.target && <DropdownMenuItem onSelect={() => void navigator.clipboard?.writeText((row.target as { function_id: string }).function_id)}>Copy the function's name</DropdownMenuItem>}
        {can('stop') && (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuItem onSelect={() => ask('stop')}>Stop…</DropdownMenuItem>
          </>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  )
  return (
    <li className={`cp-sc-row ${selected ? 'is-selected' : ''} ${row.enabled && !row.broken ? '' : 'is-off'}`}>
      <span className="cp-sc-i" aria-hidden="true">
        <Icon size={16} />
      </span>
      <button type="button" className="cp-sc-n" disabled={!activity} aria-current={selected || undefined} onClick={() => activity && onSelect(selected ? null : activity.id)}>
        <b className={name.mono ? 'cp-ui-mono' : undefined}>{name.name}</b>
        <span>{phraseOf(row, now, viewer)}</span>
      </button>
      {narrow && (
        <span className="cp-sc-c">
          <LastRun row={row} fires={fires} now={now} quiet />
          {menu}
        </span>
      )}
      <DayLane lane={laneOf(row, fires, all.day, now)} />
      {!narrow && (
        <span className={`cp-sc-c ${next.at ? '' : 'cp-ui-faint'}`} title={row.broken}>
          {next.word === 'Paused' && <Pause size={16} />}
          {next.word}
        </span>
      )}
      {!narrow && !tight && (
        <>
          <LastRun row={row} fires={fires} now={now} />
          <span className="cp-sc-c" title={row.owner.name}>
            <Owner size={16} />
            <span className="cp-ui-trunc">{owner.word}</span>
          </span>
          <span className="cp-sc-acts">
            {can('resume') ? (
              <Button size="sm" variant="secondary" onClick={() => ask('resume')}>
                <Play size={16} />
                Resume
              </Button>
            ) : (
              <>
                {can('run') && (
                  <IconButton label={`Run ${name.name} now`} size="sm" variant="ghost" onClick={() => ask('run')}>
                    <Play size={16} />
                  </IconButton>
                )}
                {can('pause') && (
                  <IconButton label={`Pause ${name.name}`} size="sm" variant="ghost" onClick={() => ask('pause')}>
                    <Pause size={16} />
                  </IconButton>
                )}
              </>
            )}
            {menu}
          </span>
        </>
      )}
    </li>
  )
}

// --- the detail ------------------------------------------------------------------------------------------

const PAGE = 14
const LISTED = 5

/** One schedule: when, what it starts and where, and how its last runs went. No CPU, memory or port: it has none. */
export function ScheduleDetail({
  host,
  row,
  activity,
  layout,
  projectName,
  line,
  onClose,
  onAsk,
  onOpen,
  onOpenConversation,
  onChanged,
}: {
  host: Host
  row: ScheduleRow
  activity: ActivitySummary
  layout: 'side' | 'drill'
  projectName: (id: string | null) => string | null
  line: ReactNode | null
  onClose: () => void
  onAsk: (request: PreviewRequest) => void
  onOpen: (activityId: string) => void
  onOpenConversation: (sessionId: string) => void
  onChanged: () => void
}) {
  const now = useMinute()
  const viewer = viewerZone()
  const [editing, setEditing] = useState(false)
  const [shown, setShown] = useState(LISTED)
  const workflow = startsOf(row) === 'workflow'
  const read = useCallback(async () => {
    const [get, runs, started] = await Promise.all([
      host.iii.call<{ schedule: ScheduleRow }>('cron::schedules::get', { id: row.id, viewer_timezone: viewer }).catch(() => null),
      host.iii.call<{ runs: CronRun[]; before?: string }>('cron::runs::list', { id: row.id, limit: PAGE }),
      workflow ? host.iii.call<ListResponse>('control-plane::activities::list', { filter: { state: 'all', started_from_ref: activity.id }, order: 'recent', limit: 50 }).catch(() => null) : null,
    ])
    return { full: get?.schedule ?? null, runs: runs.runs, started: started?.activities ?? [] }
  }, [host, row.id, viewer, workflow, activity.id])
  const live = useRead(host, 'schedule', read, SCHEDULE_EVENTS)
  const full = live.data?.full ?? row
  const runs = live.data?.runs ?? []
  const bars = useMemo(() => runBars(runs), [runs])
  const drill = layout === 'drill'
  const Icon = STARTS_ICON[startsOf(row)]
  const name = scheduleName(row)
  const does = doesOf(full)
  const project = projectName(activity.project_id)
  const next = nextOf(row, now)
  const owner = ownerOf(row)
  const can = (action: string) => activity.capabilities.includes(action)
  const ask = (action: string) => onAsk(askFor(action, full, activity, project, 'detail'))
  const size = drill ? 'lg' : 'sm'

  const linkOf = (run: CronRun): (() => void) | null => {
    if (run.session_id) return () => onOpenConversation(run.session_id as string)
    const found = workflow ? runStarted(run, live.data?.started ?? []) : null
    return found ? () => onOpen(found.id) : null
  }

  return (
    <aside className={`cp-det cp-scd ${drill ? 'is-drill' : 'is-side'}`} aria-label={name.name}>
      {drill && (
        <Button className="cp-scd-back" size="md" variant="ghost" onClick={onClose}>
          <ArrowLeft size={16} />
          Schedules
        </Button>
      )}
      <header className="cp-det-h">
        <span className="cp-det-i" aria-hidden="true">
          <Icon size={16} />
        </span>
        <h3 className={name.mono ? 'cp-ui-mono' : undefined}>{name.name}</h3>
        {!drill && (
          <IconButton label="Close details" size="sm" variant="ghost" onClick={onClose}>
            <X size={16} />
          </IconButton>
        )}
      </header>
      <div className="cp-det-b">
        <div>
          <p className="cp-scd-when">{phraseOf(row, now, viewer)}</p>
          <p className="cp-ui-faint cp-scd-next">{next.at ? `Next ${next.word.charAt(0).toLowerCase()}${next.word.slice(1)}` : next.word}</p>
        </div>
        {row.broken && <StatusPanel variant="alert" headline="It can't run" detail={`${row.broken} Stop it and make it again.`} />}
        <div className="cp-scd-flow" role="img" aria-label={`On this schedule, ${does.word}${project ? `, in ${project}` : ''}`}>
          <span className="cp-scd-node">
            <i>
              <Clock size={16} />
            </i>
          </span>
          <s />
          <span className="cp-scd-node is-what">
            <i>
              <Icon size={16} />
            </i>
            <b className={does.mono ? 'cp-ui-mono' : undefined} title={does.word}>
              {does.word}
            </b>
          </span>
          {project && (
            <>
              <s />
              <span className="cp-scd-node" title={project}>
                <i className="cp-scd-letter">{projectLetter(project)}</i>
              </span>
            </>
          )}
        </div>
        <section className="cp-scd-runs" aria-label="Last runs">
          <div className="cp-scd-rh">
            <b>Last runs</b>
            {bars.length > 1 && <span className="cp-ui-faint">height is how long it took</span>}
          </div>
          {live.error && !live.data ? (
            <StatusPanel
              variant="alert"
              headline="Couldn't load its runs"
              detail={live.error}
              action={
                <Button size="sm" variant="secondary" onClick={live.refresh}>
                  Try again
                </Button>
              }
            />
          ) : live.loading ? (
            <Skeleton className="cp-ui-sk" style={{ width: '100%', height: 56 }} />
          ) : runs.length === 0 ? (
            <p className="cp-ui-meta">{next.at ? 'It has not run yet.' : 'It never ran.'}</p>
          ) : (
            <>
              {bars.length > 1 && (
                <div className="cp-bars">
                  {bars.map((b) => (
                    <i key={b.id} role="img" aria-label={b.label} title={b.label} className={`is-${b.tone}`} style={{ ['--h' as string]: `${b.height}%` }} />
                  ))}
                </div>
              )}
              <ul>
                {runs.slice(0, shown).map((run) => (
                  <RunRow key={run.id} run={run} now={now} onOpen={linkOf(run)} />
                ))}
              </ul>
              {runs.length > shown && (
                <Button size="sm" variant="ghost" onClick={() => setShown(PAGE)}>
                  {`${runs.length - shown} more`}
                </Button>
              )}
            </>
          )}
        </section>
        {row.origin !== 'saved' && (
          <p className="cp-ui-meta">{owner.kind === 'worker' ? `${owner.word} made this in its code, so it changes there. Here it only shows that each call went out.` : 'A chat made this. Ask in that chat to change it. Here it only shows that each call went out.'}</p>
        )}
      </div>
      {line ? (
        <footer className="cp-det-f">{line}</footer>
      ) : (
        (activity.capabilities.length > 0 || row.owner.session_id) && (
          <footer className="cp-det-f">
            {can('run') && (
              <Button size={size} variant="primary" onClick={() => ask('run')}>
                <Play size={16} />
                Run now
              </Button>
            )}
            {can('pause') && (
              <Button size={size} variant="secondary" onClick={() => ask('pause')}>
                <Pause size={16} />
                Pause
              </Button>
            )}
            {can('resume') && (
              <Button size={size} variant="secondary" onClick={() => ask('resume')}>
                <Play size={16} />
                Resume
              </Button>
            )}
            {can('stop') && (
              <Button size={size} variant="secondary" onClick={() => ask('stop')}>
                <CircleStop size={16} />
                Stop
              </Button>
            )}
            {row.origin === 'chat' && row.owner.session_id && (
              <Button size={size} variant="secondary" onClick={() => onOpenConversation(row.owner.session_id as string)}>
                <MessageSquare size={16} />
                Open its chat
              </Button>
            )}
            <span className="cp-ui-sp" />
            {full.origin === 'saved' && !full.broken && !full.redacted && full.revision != null && (
              <IconButton label="Edit this schedule" size={drill ? 'touch' : 'sm'} variant="ghost" disabled={!live.data?.full} onClick={() => setEditing(true)}>
                <Pencil size={16} />
              </IconButton>
            )}
          </footer>
        )
      )}
      {editing && (
        <EditSchedule
          host={host}
          row={full}
          onClose={() => setEditing(false)}
          onSaved={() => {
            setEditing(false)
            live.refresh()
            onChanged()
          }}
        />
      )}
    </aside>
  )
}

function RunRow({ run, now, onOpen }: { run: CronRun; now: number; onOpen: (() => void) | null }) {
  const at = runAt(run)
  const tone = toneOfRun(run.status)
  const body = (
    <>
      <i className={`cp-sc-dot is-${tone}`} role="img" aria-label={wentOf(run.status)} />
      <span className="cp-scd-at">
        {at != null ? whenOf(at, now) : wentOf(run.status)}
        {tone !== 'ok' && tone !== 'sent' && <span className="cp-ui-faint">{` · ${wentOf(run.status)}${run.count ? ` ${run.count} times` : ''}`}</span>}
        {run.error && <span className="cp-scd-err">{run.error}</span>}
      </span>
      {run.took_ms != null && <span className="cp-ui-mono cp-ui-faint">{tookOf(run.took_ms)}</span>}
      {onOpen && <ArrowRight size={16} />}
    </>
  )
  return (
    <li>
      {onOpen ? (
        <button type="button" className="cp-scd-run" onClick={onOpen}>
          {body}
        </button>
      ) : (
        <span className="cp-scd-run">{body}</span>
      )}
    </li>
  )
}

/** The pencil: its name, what the agent is told, and when, for the rules New work can make. */
function EditSchedule({ host, row, onClose, onSaved }: { host: Host; row: ScheduleRow; onClose: () => void; onSaved: () => void }) {
  const viewer = viewerZone()
  const agent = row.target && 'agent' in row.target ? row.target.agent : null
  const [name, setName] = useState(row.name ?? '')
  const [prompt, setPrompt] = useState(agent?.prompt ?? '')
  const first = useMemo(() => everyFrom(row, viewer), [row, viewer])
  const [every, setEvery] = useState<Every | null>(first)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const expression = every ? expressionOf(every) : null
  const change = {
    ...(name.trim() !== (row.name ?? '') ? { name: name.trim() } : {}),
    ...(first && every && expression && (every.day !== first.day || every.time !== first.time) ? { expression, timezone: viewer } : {}),
    ...(agent && prompt.trim() !== (agent.prompt ?? '').trim() ? { target: { agent: { ...agent, chat: undefined, prompt: prompt.trim() } } } : {}),
  }
  const ready = Object.keys(change).length > 0 && name.trim() !== '' && (!agent || prompt.trim() !== '') && (!every || expression != null)
  const save = async () => {
    if (!ready || saving) return
    setSaving(true)
    setError(null)
    try {
      await host.iii.call('cron::schedules::update', { id: row.id, revision: row.revision, ...change })
      onSaved()
    } catch (cause) {
      setError(errorCode(cause) === 'REVISION_CONFLICT' || /REVISION_CONFLICT/.test(errorMessage(cause)) ? 'It changed while this was open. Close this, look at it again and repeat the change.' : errorMessage(cause))
      setSaving(false)
    }
  }
  return (
    <Dialog open onOpenChange={(open) => !open && !saving && onClose()}>
      <DialogContent className="cp-ed">
        <DialogTitle>Edit schedule</DialogTitle>
        <DialogDescription className="cp-ui-vh">Changes the next runs. What already ran stays as it was.</DialogDescription>
        <label className="cp-ed-f">
          Name
          <Input value={name} onChange={setName} disabled={saving} maxLength={120} />
        </label>
        {agent && (
          <label className="cp-ed-f">
            Instruction
            <ShadcnTextarea rows={4} value={prompt} disabled={saving} onChange={(e) => setPrompt(e.target.value)} />
          </label>
        )}
        <div className="cp-ed-f">
          When
          {every ? (
            <>
              <span className="cp-ed-every">
                Every <EveryPicker every={every} onEvery={setEvery} disabled={saving} />
              </span>
              <NextDays host={host} every={every} />
            </>
          ) : (
            <span className="cp-ui-desc">{phraseOf(row, Date.now(), viewer)}</span>
          )}
        </div>
        {error && <StatusPanel variant="alert" role="alert" headline="Couldn't save it" detail={error} />}
        <div className="cp-co-dialog-act">
          <Button variant="ghost" onClick={onClose} disabled={saving}>
            Cancel
          </Button>
          <Button variant="primary" onClick={() => void save()} disabled={!ready || saving}>
            {saving && <LoaderCircle size={16} className="iii-ui-spin" />}
            Save
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}
