/**
 * The Schedules lens (review 2.4): each schedule with its day as a lane, when it runs next, how the last run went
 * and who owns it; and the detail of one. Read from the cron worker.
 */

import { Button, DropdownMenuItem, IconButton } from './held'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  EmptyState,
  type Host,
  Input,
  ShadcnTextarea,
  Skeleton,
  StatusPanel,
} from '@iii-dev/console-ui'
import { Chart } from '@iii-dev/native-ui-web/parts'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { ArrowLeft, ArrowRight, Bot, CalendarClock, ChevronDown, ChevronRight, CircleStop, Clock, Ellipsis, LoaderCircle, MessageSquare, Pause, Pencil, Play, SearchX, Server, Trash2, User, Workflow, X, Zap } from '@iii-workers/icons'
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { type Live, useRead } from './live'
import { useInPlace } from './still'
import { projectLetter } from './company'
import {
  agoOf,
  type AskedRun,
  cadenceOf,
  type Clock as WallClock,
  dayOf,
  doesOf,
  everyFrom,
  expressionOf,
  housekeepingLane,
  isAwaited,
  isBehind,
  type Lane,
  LANE_FIRES,
  lanesOf,
  lastOf,
  newestOf,
  nextOf,
  ownedBy,
  ownerOf,
  readOne,
  readRuns,
  readSchedules,
  type Run,
  runAt,
  barsOf,
  runStarted,
  sentNote,
  scheduleName,
  type ScheduleRow,
  type Schedules,
  type ScheduleSort,
  sortSchedules,
  splitHousekeeping,
  startsOf,
  targetWith,
  tookText,
  toneOf,
  unsaved,
  wentOf,
  whenText,
  whyOf,
} from './schedules-model'
import type { ActivitySummary, ListResponse, PreviewRequest } from './types'
import { EveryPicker, NextDays, viewerZone, type When } from './when'

export const SCHEDULE_EVENTS = ['cron::on-run', 'cron::on-schedule-changed'] as const

/**
 * The schedules and their day, read again when one runs or changes, and when the day does. `ran` is told of each Run
 * now by its activity: its row says so at once, and is read again until that run ended.
 */
export function useSchedules(host: Host): Live<Schedules> & { ran: (activityId: string) => void } {
  const [asked, setAsked] = useState<ReadonlyMap<string, AskedRun>>(new Map())
  const askedNow = useRef(asked)
  const read = useCallback(async (): Promise<Schedules> => {
    const day = dayOf(Date.now())
    const viewer_timezone = viewerZone()
    const [list, fires] = await Promise.all([host.iii.call('cron::schedules::list', { viewer_timezone }), host.iii.call('cron::schedules::fires', { ...day, viewer_timezone, max_per_schedule: LANE_FIRES }).catch(() => null)])
    const sent = await Promise.all(
      unsaved(list, askedNow.current).map(async (id) => [id, readRuns(await host.iii.call('cron::runs::list', { id, limit: 1 }).catch(() => null)).runs[0]] as const),
    )
    return readSchedules(list, fires, day, new Map(sent.flatMap(([id, run]) => (run ? [[id, run] as const] : []))))
  }, [host])
  const live = useRead(host, 'schedules', read, SCHEDULE_EVENTS)
  const { refresh } = live
  const data = useMemo(() => live.data && { ...live.data, asked }, [live.data, asked])
  const now = useMinute()
  const known = useRef(data)
  known.current = data
  // Once a tick of the clock, never once an answer: one that is behind still would be asked for without end.
  useEffect(() => {
    const all = known.current
    if (all && (now >= all.window.to || isBehind(all, now))) refresh()
  }, [now, refresh])
  // A call that just went out is asked about until its answer is there.
  useEffect(() => {
    if (!data || !isAwaited(data, Date.now())) return
    const t = setTimeout(refresh, 3000)
    return () => clearTimeout(t)
  }, [data, refresh])
  const ran = useCallback(
    (activityId: string) => {
      const row = known.current?.rows.find((r) => isItsActivity(r, activityId))
      if (row) {
        askedNow.current = new Map(askedNow.current).set(row.id, { after: newestOf(row, known.current?.sent ?? new Map())?.id ?? null, at: Date.now() })
        setAsked(askedNow.current)
      }
      refresh()
    },
    [refresh],
  )
  return { ...live, data, ran }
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
const isItsActivity = (row: Pick<ScheduleRow, 'id'>, activityId: string) => activityId.endsWith(`:cron:schedule:${row.id}`)

const activityOf = (row: Pick<ScheduleRow, 'id'>, activities: readonly ActivitySummary[]): ActivitySummary | null => activities.find((a) => isItsActivity(row, a.id)) ?? null

export const inProject = (row: Pick<ScheduleRow, 'id'>, activities: readonly ActivitySummary[], project: string | null): boolean => !project || activityOf(row, activities)?.project_id === project

export const scheduleOf = (activity: ActivitySummary | null, rows: readonly ScheduleRow[] | undefined): ScheduleRow | null => (activity && rows?.find((row) => isItsActivity(row, activity.id))) ?? null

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

const longOwner = (row: ScheduleRow) => (row.owner.kind === 'worker' ? `Written in the code of ${row.owner.name ?? 'a worker'}` : row.owner.kind === 'chat' ? `Made by the chat ${row.owner.name ?? ''}`.trim() : undefined)

/** What the question about a schedule says before it runs, pauses or stops. */
function askFor(action: string, row: ScheduleRow, activity: ActivitySummary, project: string | null, from: 'row' | 'detail'): PreviewRequest {
  const what = { agent: 'an agent', workflow: 'a workflow', function: doesOf(row).word }[startsOf(row)]
  const note = action === 'run' ? `Starts ${what}${project ? ` in ${project}` : ''}` : undefined
  // It lives only in its chat: there is no pause to come back from, so it is not a Stop.
  const as = action === 'stop' && row.origin === 'chat' ? ('remove' as const) : undefined
  return { action, target: { activity_id: activity.id }, title: scheduleName(row).name, from, note, as }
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
  const q = search.trim().toLowerCase()
  const keep = (r: ScheduleRow) =>
    inProject(r, activities, project) &&
    (!q || (all != null && [scheduleName(r).name, doesOf(r).word, cadenceOf(r, all.clock, now), ownerOf(r).word].some((w) => w.toLowerCase().includes(q))))
  // The next one to run goes first, so every run moves them: not under a hand. A new one is at the end, where it moves nothing.
  const sorted = useInPlace(sortSchedules(all?.rows.filter(keep) ?? [], sort), { id: (r) => r.id, left: () => null, asked: JSON.stringify([project, q, sort, all != null]), last: true })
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
  const lanes = lanesOf(all, now)
  const { rows, internal } = splitHousekeeping(sorted)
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
          <Row key={row.id} row={row} all={all} lane={lanes.get(row.id)} now={now} {...props} />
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
                  <DayLane lane={housekeepingLane(internal.flatMap((r) => lanes.get(r.id) ?? []))} />
                  <span className="cp-ui-faint">{firstOf(internal, all, now)}</span>
                </>
              )}
            </button>
          </li>
        )}
        {openInternal && internal.map((row) => <Row key={row.id} row={row} all={all} lane={lanes.get(row.id)} now={now} {...props} />)}
      </ul>
    </section>
  )
}

/** The word of the one that runs first. */
function firstOf(rows: readonly ScheduleRow[], all: Schedules, now: number): string {
  const next = rows.map((r) => nextOf(r, all, now)).filter((n) => n.at != null)
  return next.sort((a, b) => (a.at ?? 0) - (b.at ?? 0))[0]?.word ?? ''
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

function LastRun({ row, all, now, quiet }: { row: ScheduleRow; all: Schedules; now: number; quiet?: boolean }) {
  const last = lastOf(row, all, now)
  // The runs of a worker's housekeeping are not read: whether it ran is not known here.
  if (!last) return quiet ? null : <span className="cp-ui-faint">{row.internal ? '' : 'Not yet'}</span>
  const ago = last.at != null ? agoOf(last.at, now) : null
  return (
    <span className="cp-sc-c" title={last.why ?? undefined}>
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

function Row({ row: listed, all, lane, now, activities, projectName, selectedId, onSelect, onAsk, onOpenConversation, line, narrow, tight }: SchedulesProps & { row: ScheduleRow; all: Schedules; lane: Lane | undefined; now: number }) {
  const activity = activityOf(listed, activities)
  const row = ownedBy(listed, activity)
  const removes = row.origin === 'chat'
  const Icon = STARTS_ICON[startsOf(row)]
  const name = scheduleName(row)
  const owner = ownerOf(row)
  const Owner = OWNER_ICON[owner.kind]
  const next = nextOf(row, all, now)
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
        {can('run') && <DropdownMenuItem acts onSelect={() => ask('run')}>Run now</DropdownMenuItem>}
        {can('pause') && <DropdownMenuItem acts onSelect={() => ask('pause')}>Pause</DropdownMenuItem>}
        {can('resume') && <DropdownMenuItem acts onSelect={() => ask('resume')}>Resume</DropdownMenuItem>}
        {row.owner.sessionId && <DropdownMenuItem onSelect={() => onOpenConversation(row.owner.sessionId as string)}>Open its chat</DropdownMenuItem>}
        {row.target?.kind === 'function' && <DropdownMenuItem onSelect={() => row.target?.kind === 'function' && void navigator.clipboard?.writeText(row.target.fn)}>Copy the function's name</DropdownMenuItem>}
        {can('stop') && (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuItem acts onSelect={() => ask('stop')}>{removes ? 'Remove…' : 'Stop…'}</DropdownMenuItem>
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
        <span>{cadenceOf(row, all.clock, now)}</span>
      </button>
      {narrow && (
        <span className="cp-sc-c">
          <LastRun row={row} all={all} now={now} quiet />
          {menu}
        </span>
      )}
      {lane && <DayLane lane={lane} />}
      {!narrow && (
        <span className={`cp-sc-c ${next.at != null ? '' : 'cp-ui-faint'}`} title={row.broken ?? undefined}>
          {next.word === 'Paused' && <Pause size={16} />}
          {next.word}
        </span>
      )}
      {!narrow && !tight && (
        <>
          <LastRun row={row} all={all} now={now} />
          <span className="cp-sc-c" title={longOwner(row)}>
            <Owner size={16} />
            {row.origin === 'chat' && row.owner.sessionId ? (
              <button type="button" className="cp-sc-chat cp-ui-trunc" onClick={() => onOpenConversation(row.owner.sessionId as string)}>
                {owner.word}
              </button>
            ) : (
              <span className="cp-ui-trunc">{owner.word}</span>
            )}
          </span>
          <span className="cp-sc-acts">
            {can('resume') ? (
              <Button acts size="sm" variant="secondary" onClick={() => ask('resume')}>
                <Play size={16} />
                Resume
              </Button>
            ) : (
              <>
                {can('run') && (
                  <IconButton acts label={`Run ${name.name} now`} size="sm" variant="ghost" onClick={() => ask('run')}>
                    <Play size={16} />
                  </IconButton>
                )}
                {can('pause') && (
                  <IconButton acts label={`Pause ${name.name}`} size="sm" variant="ghost" onClick={() => ask('pause')}>
                    <Pause size={16} />
                  </IconButton>
                )}
                {removes && can('stop') && (
                  <IconButton acts label={`Remove ${name.name}`} size="sm" variant="ghost" onClick={() => ask('stop')}>
                    <Trash2 size={16} />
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
  row: listed,
  all,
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
  all: Schedules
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
  const { clock } = all
  const [editing, setEditing] = useState(false)
  const [shown, setShown] = useState(LISTED)
  const workflow = startsOf(listed) === 'workflow'
  const read = useCallback(async () => {
    const [get, runs, started] = await Promise.all([
      host.iii.call('cron::schedules::get', { id: listed.id, viewer_timezone: viewerZone() }).catch(() => null),
      host.iii.call('cron::runs::list', { id: listed.id, limit: PAGE }),
      workflow ? host.iii.call<ListResponse>('control-plane::activities::list', { filter: { state: 'all', started_from_ref: activity.id }, order: 'recent', limit: 50 }).catch(() => null) : null,
    ])
    return { full: readOne(get), runs: readRuns(runs), started: started?.activities ?? [] }
  }, [host, listed.id, workflow, activity.id])
  const live = useRead(host, 'schedule', read, SCHEDULE_EVENTS)
  // The list was read again, and says another last run or another next one: so do the runs under it.
  const last = lastOf(listed, all, now)
  const said = `${listed.nextAt} ${last?.at} ${last?.word}`
  const { refresh } = live
  const heard = useRef(said)
  useEffect(() => {
    if (heard.current !== said) refresh()
    heard.current = said
  }, [said, refresh])
  const row = ownedBy(listed, activity)
  const full = ownedBy(live.data?.full ?? listed, activity)
  const answer = live.data?.runs
  const runs = answer?.runs ?? []
  const bars = useMemo(() => (answer ? barsOf(answer, PAGE, clock, now) : null), [answer, clock, now])
  const note = sentNote(runs.slice(0, shown), now)
  const drill = layout === 'drill'
  const Icon = STARTS_ICON[startsOf(row)]
  const name = scheduleName(row)
  const does = doesOf(full)
  const project = projectName(activity.project_id)
  const next = nextOf(row, all, now)
  const owner = ownerOf(row)
  const can = (action: string) => activity.capabilities.includes(action)
  const ask = (action: string) => onAsk(askFor(action, full, activity, project, 'detail'))
  const size = drill ? 'lg' : 'sm'

  const linkOf = (run: Run): (() => void) | null => {
    const chat = full.target?.kind === 'agent' ? full.target.chat : run.sessionId
    if (chat) return () => onOpenConversation(chat)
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
          <p className="cp-scd-when">{cadenceOf(row, clock, now)}</p>
          <p className="cp-ui-faint cp-scd-next">{next.at != null ? `Next ${/^(To|In|Now)/.test(next.word) ? next.word.charAt(0).toLowerCase() + next.word.slice(1) : next.word}` : next.word}</p>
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
            {bars && bars.runs.length > 1 && <span className="cp-ui-faint">height is how long it took</span>}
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
            <p className="cp-ui-meta">{next.at != null ? 'It has not run yet.' : 'It never ran.'}</p>
          ) : (
            <>
              {bars && bars.runs.length > 1 && <RunBars bars={bars} linkOf={linkOf} />}
              <ul>
                {runs.slice(0, shown).map((run) => (
                  <RunRow key={run.id} run={run} clock={clock} now={now} onOpen={linkOf(run)} />
                ))}
              </ul>
              {runs.length > shown && (
                <Button size="sm" variant="ghost" onClick={() => setShown(PAGE)}>
                  {`${runs.length - shown} more`}
                </Button>
              )}
              {note && <p className="cp-ui-meta">{note}</p>}
            </>
          )}
        </section>
        {row.origin !== 'saved' && (
          <p className="cp-ui-meta">{owner.kind === 'worker' ? `${owner.word} made this in its code, so it changes there.` : `${row.owner.name ? `“${row.owner.name}”` : 'A chat'} made this. Ask in that chat to change it.`}</p>
        )}
      </div>
      {line ? (
        <footer className="cp-det-f">{line}</footer>
      ) : (
        (activity.capabilities.length > 0 || row.owner.sessionId) && (
          <footer className="cp-det-f">
            {can('run') && (
              <Button acts size={size} variant="primary" onClick={() => ask('run')}>
                <Play size={16} />
                Run now
              </Button>
            )}
            {can('pause') && (
              <Button acts size={size} variant="secondary" onClick={() => ask('pause')}>
                <Pause size={16} />
                Pause
              </Button>
            )}
            {can('resume') && (
              <Button acts size={size} variant="secondary" onClick={() => ask('resume')}>
                <Play size={16} />
                Resume
              </Button>
            )}
            {row.origin === 'chat' && row.owner.sessionId && (
              <Button size={size} variant="secondary" onClick={() => onOpenConversation(row.owner.sessionId as string)}>
                <MessageSquare size={16} />
                Open its chat
              </Button>
            )}
            {can('stop') && (
              <Button acts size={size} variant="ghost" onClick={() => ask('stop')}>
                {row.origin === 'chat' ? <Trash2 size={16} /> : <CircleStop size={16} />}
                {row.origin === 'chat' ? 'Remove' : 'Stop'}
              </Button>
            )}
            <span className="cp-ui-sp" />
            {full.origin === 'saved' && !full.broken && !full.redacted && full.saved && (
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
          clock={clock}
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

/** The bars open the run they stand for, as the rows under them do. */
function RunBars({ bars, linkOf }: { bars: ReturnType<typeof barsOf>; linkOf: (run: Run) => (() => void) | null }) {
  const opens = bars.runs.some((run) => linkOf(run))
  return (
    <div className="nui-root cp-bars">
      <Chart
        kind="bar"
        height={64}
        series={bars.seconds}
        max={bars.max}
        tones={bars.tones.map((tone) => tone ?? 'success')}
        labels={bars.labels}
        format={(seconds) => tookText(seconds * 1000)}
        onSelect={opens ? (i) => bars.runs[i] && linkOf(bars.runs[i])?.() : undefined}
      />
    </div>
  )
}

function RunRow({ run, clock, now, onOpen }: { run: Run; clock: WallClock; now: number; onOpen: (() => void) | null }) {
  const at = runAt(run)
  const tone = toneOf(run, now)
  const word = wentOf(run, now)
  const why = whyOf(run, clock)
  const body = (
    <>
      <i className={`cp-sc-dot is-${tone}`} role="img" aria-label={word} />
      <span className="cp-scd-at">
        {at != null ? whenText(clock, at, now) : word}
        {at != null && <span className="cp-ui-faint">{` · ${word}`}</span>}
        {why && <span className="cp-scd-err">{why}</span>}
      </span>
      {run.tookMs != null && <span className="cp-ui-mono cp-ui-faint">{tookText(run.tookMs)}</span>}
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
function EditSchedule({ host, row, clock, onClose, onSaved }: { host: Host; row: ScheduleRow; clock: WallClock; onClose: () => void; onSaved: () => void }) {
  const agent = row.target?.kind === 'agent' ? row.target : null
  const [name, setName] = useState(row.name ?? '')
  const [prompt, setPrompt] = useState(agent?.prompt ?? '')
  const first = useMemo(() => everyFrom(row, clock), [row, clock])
  const [when, setWhen] = useState<When>(first)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const written = expressionOf(when.form)
  const change = {
    ...(name.trim() !== (row.name ?? '') ? { name: name.trim() } : {}),
    ...(when !== first && 'expression' in written && (written.expression !== row.expression || when.timezone !== row.timezone) ? { expression: written.expression, timezone: when.timezone } : {}),
    ...(agent && prompt.trim() !== (agent.prompt ?? '').trim() ? { target: targetWith(agent, prompt.trim()) } : {}),
  }
  const ready = Object.keys(change).length > 0 && name.trim() !== '' && (!agent || prompt.trim() !== '') && 'expression' in written
  const save = async () => {
    if (!ready || saving) return
    setSaving(true)
    setError(null)
    try {
      await host.iii.call('cron::schedules::update', { id: row.id, revision: row.saved?.revision, ...change })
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
          <EveryPicker lead when={when} onWhen={setWhen} disabled={saving} />
          <NextDays host={host} when={when} />
        </div>
        {error && <StatusPanel variant="alert" role="alert" headline="Couldn't save it" detail={error} />}
        <div className="cp-scd-ed-f">
          <Button variant="ghost" onClick={onClose} disabled={saving}>
            Cancel
          </Button>
          <Button acts variant="primary" onClick={() => void save()} disabled={!ready || saving}>
            {saving && <LoaderCircle size={16} className="iii-ui-spin" />}
            Save
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}
