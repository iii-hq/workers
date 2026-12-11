import { Button, EmptyState, Panel, PanelHeader, SegmentedControl, Skeleton } from '@iii-dev/console-ui'
import { useCopyFlash } from '@iii-dev/console-ui/hooks'
import { CalendarDays, ChevronDown, ChevronRight, Copy, ExternalLink, Pause, Play, X } from '@iii-workers/icons'
import { Fragment, type ReactNode, useContext, useEffect, useMemo, useRef, useState } from 'react'
import { type Cloud, useCloud } from './api'
import { clock } from './asked'
import { servingOf, useDeployments } from './EnvOverview'
import { FilterSelect, FilterToggle, FindField } from './Find'
import { ENDED, follow, type LogEvent, type LogLine } from './follow'
import { useStale } from './hub'
import { kindsOf, LogsChart } from './LogsChart'
import {
  dayOf,
  keeps,
  type Lane,
  lanesOf,
  lineKey,
  logsQuery,
  offsetOf,
  PERIOD_MS,
  PERIOD_WORDS,
  periodWords,
  plain,
  rangeWords,
  spanOf,
  stamp,
  sum,
  ticksOf,
  tickWords,
  timeOf,
  utcOf,
  windowOf,
  zoneName,
} from './loglines'
import { envPageUrl, plural, type Tone } from './model'
import { Dot, ErrorPanel, InShell, NewTabHint, Notice, PathBar, PlaceTitle, SectionCard, StatePill } from './parts'
import { type AreaProps, LOG_LEVELS, LOG_SOURCES, type LogsFilter, pathOf, type RouteAt } from './route'
import type { CloudLogPage, Health, LogHistogram } from './types'

type Props = AreaProps<RouteAt<'logs'>> & {
  /** What stands in for the page while the environment is not ready to read (switching, deleted). */
  blocked: ReactNode
}

const MAX_LIVE = 500
/** How many lines the card shows; Show older adds this many again. */
const PAGE = 100
const ALL = 'all'
const PAST_WHY = 'A past window has nothing new to follow'

/** The last answer of a read while it is read again for a window that moved on (same `key`): never a blank list. */
function useHeld<T>(read: Cloud<T>, key: string): Cloud<T> {
  const held = useRef<{ key: string; data: T } | null>(null)
  if (read.data) held.current = { key, data: read.data }
  const data = read.data ?? (!read.error && held.current?.key === key ? held.current.data : null)
  return data === read.data ? read : { ...read, data }
}

type Live = { id: number; line?: LogLine; missed?: number }
type Row = { key: string; line?: LogLine; missed?: number }

const LEVEL_LABEL = { debug: 'All levels', info: 'Info and above', warn: 'Warning and above', error: 'Error only' }
const LEVEL_WORD: Record<string, string> = { debug: 'Debug', info: 'Info', warn: 'Warning', error: 'Error' }
const LEVEL_TONE: Record<string, Tone> = { debug: 'ghost', info: 'ghost', warn: 'warn', error: 'alert' }
/** What iii cloud calls the places a line comes from, in the words its Logs page uses. */
const SOURCE_LABEL: Record<(typeof LOG_SOURCES)[number], string> = {
  build: 'Build',
  provisioning: 'Resources',
  release: 'Release',
  engine: 'Engine',
  worker: 'Workers',
}
const strip = (route: RouteAt<'logs'>): LogsFilter => {
  const { at: _at, env: _env, ...f } = route
  return f
}

/** The Logs page: the environment's lines as filtered, live while followed, or the lines of one trace. */
export function LogsPage({ host, status, route, go, narrow, blocked }: Props) {
  const envId = route.env
  const f = strip(route)
  const set = (patch: Partial<LogsFilter>) => go({ ...route, ...patch })
  const env = status.project?.environments.find((e) => e.id === envId)
  const feed = useDeployments(host, status, envId)
  const serving = servingOf(status, envId, feed.data?.deployments)
  const stale = useStale(host)
  const trace = f.trace
  const copyTrace = useCopyFlash(trace ?? '')

  // The window is made when the filter changes or the status is read again, so "Last hour" moves on with each read;
  // the page never rereads by itself.
  // While older pages are loaded the window stays where it is: their cursors belong to it.
  const paged = useRef(false)
  const stamp = useRef(status.refreshed_at)
  if (!paged.current) stamp.current = status.refreshed_at
  const win = useMemo(
    () => windowOf(f, Date.now(), serving?.since ?? null),
    [f.since, f.until, f.trace, f.period, f.deploy, serving?.since, stamp.current],
  )
  const query = logsQuery(f, win)
  // A relative window moves with each status read: the last answer stays until the moved window answers.
  const same = `${logsQuery(f, { until: win.until })}|${f.period ?? ''}|${f.since ?? ''}|${serving?.since ?? ''}`
  const first = useHeld(useCloud<CloudLogPage>(host, status, envId, blocked ? null : `/logs${query}`), same)
  const hist = useHeld(
    useCloud<LogHistogram>(host, status, envId, blocked || trace ? null : `/logs/histogram${query}`),
    same,
  )
  const health = useCloud<Health>(host, status, envId, blocked ? null : '/health')

  // Older pages: one cursor at a time, each page kept (they reset with the query).
  const [more, setMore] = useState<{ key: string; pages: CloudLogPage[]; asking: string | null }>({
    key: '',
    pages: [],
    asking: null,
  })
  const older = more.key === query ? more : { key: query, pages: [], asking: null }
  paged.current = older.pages.length > 0
  const asked = useCloud<CloudLogPage>(
    host,
    status,
    envId,
    older.asking ? `/logs${logsQuery(f, win, older.asking)}` : null,
  )
  useEffect(() => {
    const page = asked.data
    if (page) setMore((m) => ({ key: query, pages: [...(m.key === query ? m.pages : []), page], asking: null }))
  }, [asked.data, query])
  const next = (older.pages.at(-1) ?? first.data)?.next_cursor ?? null

  // As of: when the last read answered.
  const [readAt, setReadAt] = useState<string | null>(null)
  useEffect(() => {
    if (first.data) setReadAt(new Date().toISOString())
  }, [first.data])

  // Follow: the lines come in as the worker pushes them; the page keeps them as they came and filters on show.
  const [following, setFollowing] = useState(false)
  const [live, setLive] = useState<Live[]>([])
  const ids = useRef(0)
  // Newest first by the line's own time (workers' lines reach the stream out of order); a gap is older than what comes after it.
  const addLive = (item: Omit<Live, 'id'>) =>
    setLive((l) => {
      const t = item.line?.time ? Date.parse(item.line.time) : Number.POSITIVE_INFINITY
      const at = item.line ? l.findIndex((x) => !x.line || Date.parse(x.line.time ?? '') <= t || !x.line.time) : 0
      const i = at < 0 ? l.length : at
      return [...l.slice(0, i), { ...item, id: ids.current++ }, ...l.slice(i)].slice(0, MAX_LIVE)
    })
  // iii cloud's worker has not answered the follow yet: it is "Starting…", not live.
  const [opened, setOpened] = useState(false)
  const [ended, setEnded] = useState<string | null>(null)
  // The refusal's own sentence, when the stream ended because the worker refused it.
  const [endedWhy, setEndedWhy] = useState<string | null>(null)
  const worker = f.worker
  // A past window has nothing new to follow: picking one stops the follow.
  useEffect(() => {
    if (win.until) setFollowing(false)
  }, [win.until])
  useEffect(() => {
    if (!following) return
    first.refetch()
    setOpened(false)
    return follow<LogEvent>(
      host,
      { fn: 'logs', environment_id: envId, ...(worker ? { worker } : {}) },
      (e) => {
        if (e.type === 'line' && e.line) addLive({ line: e.line })
        else if (e.type === 'gap') addLive({ missed: e.missed ?? 0 })
        else if (e.type === 'end') {
          setEnded(e.reason ?? 'stream_ended')
          setEndedWhy(e.message ?? null)
          setFollowing(false)
        }
      },
      () => setOpened(true),
    )
  }, [host, envId, following, worker])
  const start = () => {
    setEnded(null)
    setEndedWhy(null)
    setFollowing(true)
  }

  const [open, setOpen] = useState<string | null>(null)
  const inShell = useContext(InShell)

  const numberOf = (id: string | null | undefined) =>
    id
      ? (status.deploys.find((d) => d.id === id)?.number ??
        feed.data?.deployments.find((d) => d.id === id)?.number ??
        null)
      : null

  // The rows: what was pushed (newest first, gaps where they happened), then what was read; the trace reads oldest first.
  const kept = live.filter((i) => i.missed !== undefined || (i.line && keeps(i.line, f, win)))
  const pushed = new Set(kept.flatMap((i) => (i.line ? [lineKey(i.line)] : [])))
  const read = [...(first.data?.lines ?? []), ...older.pages.flatMap((p) => p.lines)]
  const rows: Row[] = [
    ...kept.map((i) => ({ key: `live-${i.id}`, line: i.line, missed: i.missed })),
    ...read.filter((l) => !pushed.has(lineKey(l))).map((l, i) => ({ key: `${lineKey(l)}#${i}`, line: l })),
  ]
  if (trace) rows.reverse()
  const lines = rows.flatMap((r) => (r.line ? [r.line] : []))
  // The card shows a hundred lines and then more by hundreds (a trace is read whole).
  const [cap, setCap] = useState({ key: '', n: PAGE })
  const limit = trace ? rows.length : cap.key === query ? cap.n : PAGE
  const shownRows = rows.slice(0, limit)
  const shownLines = shownRows.filter((r) => r.line).length
  const lastPushed = kept.find((i) => i.line?.time)?.line?.time

  const followButton = following ? (
    <button
      type="button"
      className="iii-cloud-ovlink"
      aria-pressed
      title="Stop following"
      onClick={() => setFollowing(false)}
    >
      <Dot tone={stale ? 'warn' : opened ? 'ok' : 'ghost'} />
      {stale ? 'Following, not live' : opened ? 'Following live' : 'Starting…'}
    </button>
  ) : (
    <button
      type="button"
      className="iii-cloud-ovlink"
      disabled={!!win.until}
      title={win.until ? PAST_WHY : undefined}
      onClick={start}
    >
      <Play />
      Follow
    </button>
  )

  const deployOptions = useMemo(() => {
    const seen = new Map<string, number>()
    for (const d of status.deploys) if (d.environment_id === envId) seen.set(d.id, d.number)
    for (const d of feed.data?.deployments ?? []) seen.set(d.id, d.number)
    if (f.deploy && !seen.has(f.deploy)) seen.set(f.deploy, -1)
    return [...seen].sort((a, b) => b[1] - a[1]).slice(0, 20)
  }, [status.deploys, feed.data, envId, f.deploy])
  // The workers iii cloud's filter can name: the ones that run now (health), the ones whose lines this page has
  // read, and the one it is on.
  const running = health.data?.workers
  const workers = useMemo(
    () =>
      [
        ...new Set([
          ...(f.worker ? [f.worker] : []),
          ...(running ?? []).map((w) => w.worker),
          ...read.flatMap((l) => (l.worker ? [l.worker] : [])),
        ]),
      ].sort(),
    [read, f.worker, running],
  )

  const period = f.period ?? '7d'
  const custom = !!(f.since || f.until)
  const url = env ? envPageUrl(status, 'logs', env.name) : null
  const buckets = hist.data?.buckets
  const total = buckets ? kindsOf(f.level).reduce((n, k) => n + sum(buckets, k), 0) : null
  const filtered = !!(f.q || f.level || f.source || f.worker || f.deploy)
  // Nothing set and nothing came: the environment has no logs, not a filter that hides them.
  const none = !filtered && !custom && !trace && !f.period
  const on = [f.deploy, f.source, f.worker, f.level].filter(Boolean).length
  const [filtersOpen, setFiltersOpen] = useState(on > 0)
  // A filter that comes on (a link into this page, a bar of the chart) is never hidden behind a closed row.
  useEffect(() => {
    if (on > 0) setFiltersOpen(true)
  }, [on])

  // ---- the search and the filters ----
  const chips: ReactNode[] = []
  const chip = (key: string, label: string, remove: string, onRemove: () => void) =>
    chips.push(
      <span key={key} className="iii-cloud-logs-chip iii-cloud-logs-drop">
        {label}
        <button type="button" aria-label={remove} onClick={onRemove}>
          <X />
        </button>
      </span>,
    )
  if (trace) chip('trace', `trace ${trace.slice(0, 8)}`, 'Remove the trace filter', () => set({ trace: undefined }))
  if (custom)
    chip('window', rangeWords(f.since, f.until), 'Remove the time window', () =>
      set({ since: undefined, until: undefined }),
    )

  const periods = [
    ...(serving ? [{ value: 'live', label: `Since #${serving.number} went live` }] : []),
    ...(Object.keys(PERIOD_MS) as (keyof typeof PERIOD_MS)[]).map((p) => ({ value: p, label: PERIOD_WORDS[p] })),
  ]
  const filters = (
    <div className="iii-cloud-logs-filters">
      <div className="iii-cloud-logs-find">
        <FindField
          label="Search the lines"
          placeholder={trace ? 'Search this trace' : 'Search the lines'}
          value={f.q ?? ''}
          onCommit={(q) => set({ q: q || undefined })}
        />
        {trace ? null : (
          <FilterSelect
            label="Time range"
            bare
            icon={<CalendarDays aria-hidden />}
            value={custom ? 'window' : period}
            options={custom ? [{ value: 'window', label: periodWords(f, period, null) }, ...periods] : periods}
            on={!custom}
            onChange={(v) =>
              v !== 'window' && set({ period: v as LogsFilter['period'], since: undefined, until: undefined })
            }
          />
        )}
        <FilterToggle open={filtersOpen} n={on} onClick={() => setFiltersOpen(!filtersOpen)} />
        {chips}
      </div>
      {filtersOpen ? (
        <div className="iii-cloud-logs-row">
          <FilterSelect
            label="Deployment"
            value={f.deploy ?? ALL}
            options={[
              { value: ALL, label: 'All' },
              ...deployOptions.map(([id, n]) => ({
                value: id,
                label: n > 0 ? `#${n}${serving && n === serving.number ? ' · Current' : ''}` : 'A deployment',
              })),
            ]}
            on={!!f.deploy}
            onChange={(v) => set({ deploy: v === ALL ? undefined : v })}
          />
          <SegmentedControl
            variant="radio"
            className="iii-cloud-track"
            aria-label="Source"
            value={f.source ?? ALL}
            options={[
              { value: ALL, label: 'All', icon: false as const },
              ...LOG_SOURCES.map((s) => ({ value: s, label: SOURCE_LABEL[s], icon: false as const })),
            ]}
            onChange={(v) => set({ source: v === ALL ? undefined : (v as LogsFilter['source']) })}
          />
          <FilterSelect
            label="Worker"
            value={f.worker ?? ALL}
            options={[{ value: ALL, label: 'All' }, ...workers.map((w) => ({ value: w, label: w }))]}
            on={!!f.worker}
            onChange={(v) => set({ worker: v === ALL ? undefined : v })}
          />
          <FilterSelect
            label="Level"
            value={f.level ?? ALL}
            options={[
              { value: ALL, label: 'All levels' },
              ...LOG_LEVELS.slice(1).map((l) => ({ value: l, label: LEVEL_LABEL[l] })),
            ]}
            on={!!f.level}
            onChange={(v) => set({ level: v === ALL ? undefined : (v as LogsFilter['level']) })}
          />
        </div>
      ) : null}
      {following || trace ? null : (
        <p className="iii-cloud-desc">
          {win.until
            ? `Paused: ${PAST_WHY.toLowerCase()}. Pick a window that reaches now to follow.`
            : narrow
              ? null
              : 'Paused: new lines are not added. Follow adds them on top as they arrive.'}
        </p>
      )}
    </div>
  )

  // ---- the page's cards ----
  // A failed read says so once, with a way to read again.
  const retry = (
    <Button
      variant="secondary"
      onClick={() => {
        first.refetch()
        hist.refetch()
      }}
    >
      Try again
    </Button>
  )
  const chart = (
    <LogsChart
      data={hist.data}
      loading={hist.loading}
      failed={hist.error ? <ErrorPanel error={hist.error} action={retry} /> : null}
      title={periodWords(f, period, serving?.number ?? null)}
      level={f.level}
      narrow={narrow}
      onLevel={(level) => set({ level })}
      onRange={(since, until) => set({ since, until, period: undefined })}
    />
  )

  const lanes =
    trace && lines.length ? (
      <TraceCard trace={trace} lines={lines} more={!!next} onBack={() => set({ trace: undefined })} />
    ) : null

  const t0 = lines[0]?.time ? Date.parse(lines[0].time) : 0
  const loading = first.loading && !first.data
  const firstDay = narrow && lines[0]?.time ? dayOf(lines[0].time) : null
  // A day's lines come under its name; today's need none.
  let day = narrow ? (firstDay ?? '') : dayOf(new Date().toISOString())
  const list = shownRows.map((r) => {
    if (r.missed !== undefined)
      return (
        <li key={r.key} className="iii-cloud-logs-gap">
          <span>{`iii cloud dropped ${plural(r.missed, 'line')} here`}</span>
        </li>
      )
    const l = r.line as LogLine
    const t = l.time ? Date.parse(l.time) : 0
    const isOpen = open === r.key
    const dep = numberOf(l.deployment_id)
    const heading = l.time && dayOf(l.time) !== day ? (day = dayOf(l.time)) : null
    return (
      <Fragment key={r.key}>
        {heading ? <li className="iii-cloud-logs-day">{heading}</li> : null}
        {/* biome-ignore lint/a11y/useKeyWithClickEvents: the row's message is the button a keyboard reaches; a click anywhere on the row is the same */}
        <li
          className="iii-cloud-lrow"
          data-open={isOpen || undefined}
          data-level={l.level}
          data-trace={trace ? '' : undefined}
          onClick={() => setOpen(isOpen ? null : r.key)}
        >
          <span className="iii-cloud-lrow-time iii-cloud-mono">{l.time ? timeOf(l.time, !!trace) : ''}</span>
          <span className="iii-cloud-lrow-lvl">
            <StatePill
              state={{
                label: LEVEL_WORD[l.level ?? 'info'] ?? l.level ?? '',
                tone: LEVEL_TONE[l.level ?? 'info'] ?? 'ghost',
              }}
            />
          </span>
          <span className="iii-cloud-lrow-src">
            {SOURCE_LABEL[l.source as keyof typeof SOURCE_LABEL] ?? l.source ?? ''}
          </span>
          <span className="iii-cloud-lrow-worker iii-cloud-mono">{l.worker ?? ''}</span>
          <span className="iii-cloud-lrow-msg">
            <button type="button" className="iii-cloud-lrow-btn iii-cloud-mono" aria-expanded={isOpen}>
              {plain(l.message)}
            </button>
          </span>
          <span className="iii-cloud-lrow-dep iii-cloud-mono">
            {trace ? offsetOf(t - t0) : isOpen ? <ChevronDown aria-hidden /> : <ChevronRight aria-hidden />}
          </span>
          {isOpen ? (
            <LineDetail
              line={l}
              number={dep}
              sha={status.deploys.find((d) => d.id === l.deployment_id)?.commit.sha}
              restart={health.data}
              onTrace={trace ? undefined : () => go({ at: 'logs', env: envId, trace: l.trace_id as string })}
            />
          ) : null}
        </li>
      </Fragment>
    )
  })

  const endedNote =
    ended && !narrow ? (
      <Notice
        variant={ended === 'stream_ended' || ended === 'time_limit' ? 'info' : 'alert'}
        headline="Following stopped"
        detail={endedWhy ?? ENDED[ended] ?? `iii cloud ended the stream (${ended}).`}
        action={
          <Button size="sm" variant="secondary" onClick={start}>
            Follow again
          </Button>
        }
      />
    ) : null

  const foot = (
    <div className="iii-cloud-depfoot iii-cloud-logs-foot">
      <span className="iii-cloud-grow">
        {trace
          ? `${plural(lines.length, 'line')}${next ? ' so far' : filtered ? ' of this trace' : ': all of this trace'}`
          : total !== null && shownLines < total
            ? `Showing ${shownLines} of ${total}`
            : `${plural(shownLines, 'line')}${next && shownLines === lines.length ? ' so far' : ''}`}
        {live.length >= MAX_LIVE ? ` · only the newest ${MAX_LIVE} followed lines are kept` : ''}
      </span>
      {trace ? (
        <button type="button" className="iii-cloud-linkbtn" onClick={() => copyTrace.copy()}>
          {copyTrace.state === 'copied'
            ? 'Copied'
            : copyTrace.state === 'failed'
              ? "Couldn't copy"
              : 'Copy the trace id'}
        </button>
      ) : null}
      {next || rows.length > limit ? (
        <Button
          size="sm"
          variant="secondary"
          disabled={!!older.asking}
          onClick={() => {
            setCap({ key: query, n: limit + PAGE })
            // What is held shows first; the next page is read when it would run out.
            if (next && rows.length < limit + PAGE) setMore({ ...older, asking: next })
          }}
        >
          Show older
        </Button>
      ) : null}
    </div>
  )

  const linesCard = (
    <SectionCard
      title={trace ? 'Lines' : (firstDay ?? 'Lines')}
      label="Lines"
      className="iii-cloud-logs-lines"
      count={narrow || (total === null && !rows.length) ? undefined : trace ? lines.length : (total ?? lines.length)}
      sub={
        trace
          ? 'the whole trace, oldest first · every level'
          : narrow
            ? `Newest first · times in ${zoneName()}`
            : 'Newest first'
      }
      flush
    >
      {first.error ? (
        <div className="iii-cloud-logs-note">
          <ErrorPanel error={first.error} action={retry} />
        </div>
      ) : loading ? (
        <div className="iii-cloud-logs-note">
          <Skeleton className="iii-cloud-skeleton-row" />
        </div>
      ) : rows.length ? (
        <>
          <div className="iii-cloud-lhead" data-trace={trace ? '' : undefined} aria-hidden>
            <span>{`Time (${zoneName()})`}</span>
            <span>Level</span>
            <span>Source</span>
            <span>Origin</span>
            <span>Message</span>
            <span>{trace ? 'Offset' : ''}</span>
          </div>
          <ul className="iii-cloud-lrows">{list}</ul>
        </>
      ) : (
        <EmptyState
          compact
          title={none ? 'No logs yet' : 'No lines match'}
          description={
            following
              ? 'New lines that match come in here.'
              : none
                ? 'This environment has no logs yet.'
                : 'Nothing in this window passes these filters.'
          }
          action={
            filtered || custom || trace
              ? { label: 'Show every line', onClick: () => go({ at: 'logs', env: envId }) }
              : undefined
          }
        />
      )}
      {first.error || loading ? null : foot}
    </SectionCard>
  )

  const bar = narrow ? (
    <div className="iii-cloud-logs-bar" role="status">
      <Dot tone={following && !stale ? 'ok' : stale ? 'warn' : 'ghost'} />
      <span className="iii-cloud-logs-bartext">
        <span className="iii-cloud-logs-barhead">
          {following ? (stale ? 'Following, not live' : 'Following') : ended ? 'Stopped' : 'Not following'}
        </span>
        <span className="iii-cloud-desc">
          {following && stale
            ? `not live · ${lastPushed ? `last line ${timeOf(lastPushed)}` : 'no line yet'}`
            : following
              ? `${opened ? 'live from iii cloud' : 'starting'} · ${lastPushed ? `last line ${timeOf(lastPushed)}` : 'waiting for a line'}`
              : ended
                ? (endedWhy ?? ENDED[ended] ?? 'iii cloud ended the stream.')
                : win.until
                  ? PAST_WHY.toLowerCase()
                  : 'new lines come in at the top'}
        </span>
      </span>
      {following ? (
        <Button size="lg" variant="secondary" className="iii-cloud-logs-barbtn" onClick={() => setFollowing(false)}>
          <Pause />
          Stop
        </Button>
      ) : (
        <Button size="lg" variant="secondary" className="iii-cloud-logs-barbtn" disabled={!!win.until} onClick={start}>
          {ended ? (
            'Follow again'
          ) : (
            <>
              <Play />
              Follow
            </>
          )}
        </Button>
      )}
    </div>
  ) : null

  return (
    <>
      {inShell ? null : (
        <PathBar
          path={pathOf(route, status, narrow)}
          status={status}
          route={route}
          go={go}
          narrow={narrow}
          rule
          end={readAt ? <span className="iii-cloud-desc">as of {clock(readAt)}</span> : null}
        >
          {null}
        </PathBar>
      )}
      <div className="iii-cloud-body iii-cloud-place iii-cloud-mng iii-cloud-scroll" data-page="logs">
        {blocked ?? (
          <>
            <PlaceTitle
              className="iii-cloud-placetitle"
              title="Logs"
              line={`What ${env?.name ?? 'the environment'}'s workers wrote, newest first`}
            >
              {narrow ? null : followButton}
              {url && !narrow ? (
                <a className="iii-cloud-ovlink" href={url} target="_blank" rel="noreferrer">
                  Open in iii cloud
                  <ExternalLink aria-hidden />
                  <NewTabHint />
                </a>
              ) : null}
            </PlaceTitle>
            {filters}
            {endedNote}
            {trace ? lanes : first.error && hist.error ? null : chart}
            {linesCard}
          </>
        )}
        {bar}
      </div>
    </>
  )
}

/** A line opened: all of it, where it came from, and what to do next. */
function LineDetail({
  line,
  number,
  sha,
  restart,
  onTrace,
}: {
  line: LogLine
  number: number | null
  sha?: string
  restart: Health | null
  /** Absent while a trace is the page: it is already read. */
  onTrace?: () => void
}) {
  const copy = useCopyFlash(line.message)
  const at = line.time ? Date.parse(line.time) : 0
  // The engine restarting just before a line explains many of them: said only when health recorded it.
  const hit = restart?.events
    ?.filter((e) => e.type === 'engine_restart' && Date.parse(e.at) <= at && at - Date.parse(e.at) <= 60_000)
    .sort((a, b) => Date.parse(b.at) - Date.parse(a.at))[0]
  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents lint/a11y/noStaticElementInteractions: it only keeps a click inside it from closing the row
    <div className="iii-cloud-ldetail" onClick={(e) => e.stopPropagation()}>
      <pre className="iii-cloud-mono iii-cloud-ldetail-text">{plain(line.message)}</pre>
      <div className="iii-cloud-ldetail-foot">
        <span className="iii-cloud-ldetail-acts">
          {line.trace_id && onTrace ? (
            <Button size="sm" variant="secondary" onClick={onTrace}>
              Read this trace
            </Button>
          ) : null}
          <Button size="sm" variant="secondary" onClick={copy.copy}>
            <Copy aria-hidden />
            {copy.state === 'copied' ? 'Copied' : 'Copy the line'}
          </Button>
        </span>
        <span className="iii-cloud-ldetail-kv">
          {number ? (
            <span>
              Deploy <b>#{number}</b>
              {sha ? (
                <>
                  {' · '}
                  <span className="iii-cloud-mono">{sha.slice(0, 7)}</span>
                </>
              ) : null}
            </span>
          ) : null}
          {line.worker ? (
            <span>
              Worker <b>{line.worker}</b>
              {line.group ? `, group ${line.group}` : ''}
            </span>
          ) : (
            <span>Source {line.source}</span>
          )}
          {line.time ? <span>{`${stamp(line.time, true)} · ${utcOf(line.time)}`}</span> : null}
          {line.trace_id ? (
            <span>
              Trace <span className="iii-cloud-mono">{line.trace_id.slice(0, 8)}</span>
            </span>
          ) : (
            <span>No trace</span>
          )}
          {hit && line.time ? (
            <span>
              {`The engine restarted at ${timeOf(hit.at)}, ${at - Date.parse(hit.at) < 1000 ? 'under 1 s' : `${Math.floor((at - Date.parse(hit.at)) / 1000)} s`} before this line (health).`}
            </span>
          ) : null}
        </span>
      </div>
    </div>
  )
}

/** One trace from its lines alone: when it ran, and for each worker its first to last line. */
function TraceCard({
  trace,
  lines,
  more,
  onBack,
}: {
  trace: string
  lines: LogLine[]
  more: boolean
  onBack: () => void
}) {
  const { lanes, start, end } = lanesOf(lines)
  const span = end - start
  const at = (t: number) => (span ? (t / span) * 100 : 0)
  const same = dayOf(new Date(start).toISOString()) === dayOf(new Date(end).toISOString())
  return (
    <Panel className="iii-cloud-panel iii-cloud-trace" aria-label="The trace" role="region">
      <PanelHeader className="iii-cloud-panel-head iii-cloud-logs-head">
        <span>{`Trace ${trace.slice(0, 8)}`}</span>
        <span className="iii-cloud-desc">
          {`${stamp(new Date(start).toISOString(), true)} → ${same ? timeOf(new Date(end).toISOString(), true) : stamp(new Date(end).toISOString(), true)} · ${spanOf(span)} · ${plural(lanes.length, 'worker')} · ${plural(lines.length, 'line')}${more ? ' so far' : ''}`}
        </span>
        <span className="iii-cloud-grow" />
        <button type="button" className="iii-cloud-linkbtn" onClick={onBack}>
          Back to every line
        </button>
      </PanelHeader>
      <div className="iii-cloud-lanes">
        {lanes.map((l: Lane) => (
          <div key={l.name} className="iii-cloud-lane">
            <span>{l.name}</span>
            <span className="iii-cloud-faint">{plural(l.lines, 'line')}</span>
            <span
              className="iii-cloud-lane-track"
              role="img"
              aria-label={`${l.name}: ${offsetOf(l.from)} to ${offsetOf(l.to)}`}
            >
              <span style={{ left: `${at(l.from)}%`, width: `${Math.max(0.5, at(l.to) - at(l.from))}%` }} />
            </span>
            <span className="iii-cloud-mono iii-cloud-faint iii-cloud-lane-range">
              {l.to > l.from ? `${offsetOf(l.from)} → ${offsetOf(l.to)}` : offsetOf(l.from)}
            </span>
          </div>
        ))}
        <div className="iii-cloud-lane iii-cloud-lane-axis" aria-hidden>
          <span>worker</span>
          <span>lines</span>
          <span className="iii-cloud-lane-ticks">
            {ticksOf(span).map((t) => (
              <span key={t} style={{ left: `${at(t)}%` }}>
                {tickWords(t)}
              </span>
            ))}
          </span>
          <span className="iii-cloud-lane-range">first → last line</span>
        </div>
      </div>
      <p className="iii-cloud-desc iii-cloud-lane-note">
        From the lines alone: each bar runs from the first to the last line a worker wrote with this trace id.
      </p>
    </Panel>
  )
}
