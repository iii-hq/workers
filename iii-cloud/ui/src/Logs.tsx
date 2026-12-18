import { Button, type Host, Kbd, Skeleton } from '@iii-dev/console-ui'
import { useCopyFlash } from '@iii-dev/console-ui/hooks'
import { Bot, Clock, Copy, Download, Workflow, WrapText } from '@iii-workers/icons'
import { Fragment, type KeyboardEvent, type ReactNode, useContext, useEffect, useMemo, useRef, useState } from 'react'
import { type Cloud, useCloud } from './api'
import { clock } from './asked'
import { useChatPick } from './chatContext'
import * as cl from './cloud'
import { useLogFacets } from './cloudData'
import { servingOf, useDeployments } from './EnvOverview'
import { ENDED, follow, type LogEvent, type LogLine } from './follow'
import { askAgent, canOpenChat } from './handoff'
import { useStale } from './hub'
import { kindsOf, LogsChart } from './LogsChart'
import { LogsExplore, referenceOf } from './LogsExplore'
import { QueryBar, type Token } from './LogsQuery'
import {
  aroundWindow,
  compact,
  dayOf,
  keeps,
  type Lane,
  lanesOf,
  lineKey,
  linesText,
  logsQuery,
  offsetOf,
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
import { envPageUrl, plural } from './model'
import { ErrorPanel, InShell, NewTabHint, Notice, PathBar } from './parts'
import { type AreaProps, LOG_SOURCES, type LogsFilter, type LogsView, pathOf, type RouteAt } from './route'
import type { CloudLogPage, Health, LogHistogram, Status } from './types'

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

const LEVEL_WORD: Record<string, string> = { debug: 'debug', info: 'info', warn: 'warn', error: 'error' }
const LEVELS = ['error', 'warn', 'info', 'debug'] as const
/** What iii cloud calls the places a line comes from, in the words its Logs page uses. */
const SOURCE_LABEL: Record<(typeof LOG_SOURCES)[number], string> = {
  build: 'Build',
  provisioning: 'Resources',
  release: 'Release',
  engine: 'Engine',
  worker: 'Workers',
}
const strip = (route: RouteAt<'logs'>): LogsFilter => {
  const { at: _at, env: _env, view: _view, ...f } = route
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
  // How many lines each level, source, worker and deployment would leave: each counts with every filter but its own.
  const facets = useLogFacets(host, status, blocked ? null : envId, {
    deployment_id: f.deploy,
    source: f.source,
    worker: f.worker,
    level: f.level,
    since: win.since,
    until: win.until,
    q: f.q,
    trace_id: f.trace,
  })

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
  // The open line is what "this" is for the agent: its worker, its deployment and its words, quoted.
  const picked = rows.find((r) => r.key === open)?.line
  useChatPick(
    picked
      ? {
          place: 'logs',
          worker: picked.worker ?? undefined,
          deployment_id: picked.deployment_id ?? undefined,
          excerpt: [plain(picked.message)],
        }
      : null,
  )
  const lastPushed = kept.find((i) => i.line?.time)?.line?.time

  const [wrap, setWrap] = useState(false)
  const period = f.period ?? '7d'
  const custom = !!(f.since || f.until)
  const url = env ? envPageUrl(status, 'logs', env.name) : null
  const buckets = hist.data?.buckets
  const total = buckets ? kindsOf(f.level).reduce((n, k) => n + sum(buckets, k), 0) : null
  const filtered = !!(f.q || f.level || f.source || f.worker || f.deploy)
  // Nothing set and nothing came: the environment has no logs, not a filter that hides them.
  const none = !filtered && !custom && !trace && !f.period

  const deployOptions = useMemo(() => {
    const seen = new Map<string, number>()
    for (const d of status.deploys) if (d.environment_id === envId) seen.set(d.id, d.number)
    for (const d of feed.data?.deployments ?? []) seen.set(d.id, d.number)
    if (f.deploy && !seen.has(f.deploy)) seen.set(f.deploy, -1)
    return [...seen].sort((a, b) => b[1] - a[1]).slice(0, 20)
  }, [status.deploys, feed.data, envId, f.deploy])
  // `deploy:29` or `deploy:#29` in the query bar: the deployment of that number, or of that id.
  const deployId = (v: string) => {
    const n = Number(v.replace(/^#/, ''))
    return deployOptions.find(([id, num]) => id === v || (Number.isInteger(n) && num === n))?.[0]
  }
  // The workers iii cloud's filter can name: the ones that run now (health), the ones with lines in the facets, the
  // ones whose lines this page has read, and the one it is on.
  const running = health.data?.workers
  const counted = facets.data
  const workers = useMemo(
    () =>
      [
        ...new Set([
          ...(f.worker ? [f.worker] : []),
          ...(running ?? []).map((w) => w.worker),
          ...(counted?.workers.values ?? []).map((w) => w.value),
          ...read.flatMap((l) => (l.worker ? [l.worker] : [])),
        ]),
      ].sort(),
    [read, f.worker, running, counted],
  )

  // ---- the counts: from the facets (the whole window), else from the histogram ----
  const countsOf = (xs?: { value: string; count: number }[]) => new Map((xs ?? []).map((x) => [x.value, x.count]))
  const sourceCount = countsOf(counted?.sources)
  const workerCount = countsOf(counted?.workers.values)
  const deployCount = countsOf(counted?.deployments.values)
  const withCount = (label: string, n?: number) => (n === undefined ? label : `${label} · ${compact(n)}`)
  const levelCount = (l: (typeof LEVELS)[number]) =>
    counted
      ? counted.levels.find((x) => x.value === l)?.count
      : buckets && kindsOf(f.level).includes(l)
        ? sum(buckets, l)
        : undefined
  const errors = levelCount('error')
  const words = periodWords(f, period, serving?.number ?? null)
  const when = trace
    ? 'in this trace'
    : custom
      ? `in ${words}`
      : words.startsWith('Since')
        ? `s${words.slice(1)}`
        : `in the ${words.toLowerCase()}`
  const otherWorkers = counted?.workers.other.values
  const note =
    errors === undefined
      ? null
      : `${errors === 0 ? 'No errors' : plural(errors, 'error')} ${when}${otherWorkers ? ` · ${plural(otherWorkers, 'more worker')} not listed` : ''}`

  // ---- the query bar: the filters on are tokens at its start ----
  const tokens: Token[] = []
  const tok = (key: string, name: string, value: string, remove: string, onRemove: () => void) =>
    tokens.push({ key, name, value, remove, onRemove })
  if (trace) tok('trace', 'trace', trace.slice(0, 8), 'Remove the trace filter', () => set({ trace: undefined }))
  if (custom)
    tok('window', 'window', rangeWords(f.since, f.until), 'Remove the time window', () =>
      set({ since: undefined, until: undefined }),
    )
  if (f.deploy) {
    const n = numberOf(f.deploy)
    tok('deploy', 'deployment', n ? `#${n}` : 'a deployment', 'Remove the deployment filter', () =>
      set({ deploy: undefined }),
    )
  }
  if (f.source) tok('source', 'source', f.source, 'Remove the source filter', () => set({ source: undefined }))
  if (f.worker) tok('worker', 'worker', f.worker, 'Remove the worker filter', () => set({ worker: undefined }))
  if (f.level) tok('level', 'level', f.level, 'Remove the level filter', () => set({ level: undefined }))

  const ranges = serving ? ['live', '1h', '24h', '3d', '7d'] : ['1h', '24h', '3d', '7d']
  const save = () => {
    const href = URL.createObjectURL(new Blob([linesText(shownRows.flatMap((r) => (r.line ? [r.line] : [])))]))
    const a = document.createElement('a')
    a.href = href
    a.download = `${env?.name ?? 'environment'}-logs.txt`
    a.click()
    URL.revokeObjectURL(href)
  }
  const followButton = (
    <button
      type="button"
      className="lg-follow"
      aria-pressed={following}
      disabled={!following && !!win.until}
      title={following ? 'Stop following' : win.until ? PAST_WHY : 'Add new lines on top as they arrive'}
      onClick={() => (following ? setFollowing(false) : start())}
    >
      <span
        className={following && !stale && opened ? 'lg-pulse iii-ui-pulse' : 'lg-pulse'}
        data-state={following ? (stale ? 'warn' : opened ? 'live' : 'wait') : undefined}
      />
      {following ? (stale ? 'Following, not live' : opened ? 'Following live' : 'Starting…') : 'Follow'}
    </button>
  )
  const controls = (
    <div className="lg-controls">
      <cl.ViewToggle<LogsView | 'console'>
        value={route.view ?? 'console'}
        onChange={(v) => {
          const { view: _view, ...rest } = route
          go(v === 'explore' ? { ...rest, view: 'explore' } : rest)
        }}
        options={[
          { value: 'console', label: 'Console' },
          { value: 'explore', label: 'Explore' },
        ]}
      />
      {trace ? null : (
        <cl.RangeToggle
          ranges={ranges}
          value={custom ? '' : period}
          onChange={(v) => set({ period: v as LogsFilter['period'], since: undefined, until: undefined })}
        />
      )}
      {followButton}
      <button
        type="button"
        className="lg-tool"
        aria-label="Wrap long lines"
        aria-pressed={wrap}
        title="Wrap long lines"
        onClick={() => setWrap(!wrap)}
      >
        <WrapText aria-hidden />
      </button>
      <button
        type="button"
        className="lg-tool"
        aria-label="Download the lines shown"
        title="Download the lines shown"
        disabled={!shownLines}
        onClick={save}
      >
        <Download aria-hidden />
      </button>
    </div>
  )
  const queryRow = (
    <div className="lg-bar">
      <QueryBar
        tokens={tokens}
        text={f.q ?? ''}
        placeholder={trace ? 'Search this trace' : 'Search lines, or worker: level: source: trace: deployment:'}
        deployId={deployId}
        onText={(q) => set({ q: q || undefined })}
        onToken={(patch) => set(patch)}
      />
      {controls}
    </div>
  )
  const filters = (
    <div className="lg-filters">
      <fieldset className="lg-levels" aria-label="Level">
        {LEVELS.map((l) => {
          const n = levelCount(l)
          return (
            <button
              key={l}
              type="button"
              className="lg-level"
              data-level={l}
              aria-pressed={f.level === l}
              title={l === 'error' ? 'Errors' : `${LEVEL_WORD[l]} and above`}
              onClick={() => set({ level: f.level === l ? undefined : l })}
            >
              <span className="lg-ldot" aria-hidden />
              {l}
              {n === undefined ? null : <span className="lg-lcount">{compact(n)}</span>}
            </button>
          )
        })}
      </fieldset>
      <span className="lg-sep" aria-hidden />
      <cl.FilterSelect
        label="Worker"
        value={f.worker ?? ALL}
        options={[
          { value: ALL, label: 'All' },
          ...workers.map((w) => ({ value: w, label: withCount(w, workerCount.get(w)) })),
        ]}
        on={!!f.worker}
        onChange={(v) => set({ worker: v === ALL ? undefined : v })}
      />
      <cl.FilterSelect
        label="Source"
        value={f.source ?? ALL}
        options={[
          { value: ALL, label: 'All' },
          ...LOG_SOURCES.map((s) => ({ value: s, label: withCount(SOURCE_LABEL[s], sourceCount.get(s)) })),
        ]}
        on={!!f.source}
        onChange={(v) => set({ source: v === ALL ? undefined : (v as LogsFilter['source']) })}
      />
      <cl.FilterSelect
        label="Deployment"
        value={f.deploy ?? ALL}
        options={[
          { value: ALL, label: 'All' },
          ...deployOptions.map(([id, n]) => ({
            value: id,
            label: withCount(
              n > 0 ? `#${n}${serving && n === serving.number ? ' · live' : ''}` : 'A deployment',
              deployCount.get(id),
            ),
          })),
        ]}
        on={!!f.deploy}
        onChange={(v) => set({ deploy: v === ALL ? undefined : v })}
      />
      {note ? <span className="lg-note">{note}</span> : null}
    </div>
  )

  // ---- the page's panels ----
  // A failed read says so once, with a way to read again.
  const retry = (
    <Button
      variant="secondary"
      onClick={() => {
        first.refetch()
        hist.refetch()
        facets.refetch()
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
      level={f.level}
      narrow={narrow}
      onRange={(since, until) => set({ since, until, period: undefined })}
    />
  )

  const explore = route.view === 'explore' && !trace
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
    const heading = l.time && dayOf(l.time) !== day ? (day = dayOf(l.time)) : null
    const who = l.worker ?? SOURCE_LABEL[l.source as keyof typeof SOURCE_LABEL] ?? l.source
    return (
      <Fragment key={r.key}>
        {heading ? <li className="iii-cloud-logs-day">{heading}</li> : null}
        <li
          className="iii-cloud-lrow"
          data-open={isOpen || undefined}
          data-level={l.level}
          data-trace={trace ? '' : undefined}
        >
          {/* biome-ignore lint/a11y/useKeyWithClickEvents lint/a11y/noStaticElementInteractions: the row's message is the button a keyboard reaches; a click anywhere on the row is the same */}
          <div className="lg-line" onClick={() => setOpen(isOpen ? null : r.key)}>
            <span className="lg-time">{l.time ? timeOf(l.time, !!trace) : ''}</span>
            <span className="lg-lvl" data-level={l.level}>
              {LEVEL_WORD[l.level ?? 'info'] ?? l.level ?? ''}
            </span>
            <span className="lg-who">{who ? <cl.Chip>{who}</cl.Chip> : null}</span>
            <span className="lg-msg">
              <button type="button" className="iii-cloud-lrow-btn" aria-expanded={isOpen}>
                {plain(l.message)}
              </button>
            </span>
            {trace ? <span className="lg-off">{offsetOf(t - t0)}</span> : null}
          </div>
          {isOpen ? (
            <Peek
              host={host}
              status={status}
              line={l}
              number={numberOf(l.deployment_id)}
              sha={status.deploys.find((d) => d.id === l.deployment_id)?.commit.sha}
              restart={health.data}
              onTrace={trace ? undefined : () => go({ at: 'logs', env: envId, trace: l.trace_id as string })}
              onAround={() => l.time && go({ at: 'logs', env: envId, ...aroundWindow(l.time) })}
            />
          ) : null}
        </li>
      </Fragment>
    )
  })
  // j and k move between the lines, Enter opens one (the message is a button).
  const move = (e: KeyboardEvent<HTMLUListElement>) => {
    if ((e.key !== 'j' && e.key !== 'k') || !(e.target as HTMLElement).classList.contains('iii-cloud-lrow-btn')) return
    const rows = [...e.currentTarget.querySelectorAll<HTMLElement>('.iii-cloud-lrow-btn')]
    const i = rows.indexOf(e.target as HTMLElement)
    rows[Math.max(0, Math.min(rows.length - 1, i + (e.key === 'j' ? 1 : -1)))]?.focus()
  }

  // What the page says about following: while it follows, and why it cannot on a window that ended.
  const status_ =
    !trace && following ? (
      <p className="lg-status" role="status">
        {stale
          ? `Not live · ${lastPushed ? `last line ${timeOf(lastPushed)}` : 'no line yet'}`
          : `${opened ? 'Live from iii cloud' : 'Starting'} · ${lastPushed ? `last line ${timeOf(lastPushed)}` : 'waiting for a line'}`}
      </p>
    ) : !trace && win.until ? (
      <p className="lg-status" role="status">
        {`Paused: ${PAST_WHY.toLowerCase()}. Pick a window that reaches now to follow.`}
      </p>
    ) : null

  const endedNote = ended ? (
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
    <div className="lg-foot">
      <span className="iii-cloud-grow">
        {trace
          ? `${plural(lines.length, 'line')}${next ? ' so far' : filtered ? ' of this trace' : ': all of this trace'} · Oldest first`
          : `${
              total !== null && shownLines < total
                ? `Showing ${shownLines} of ${total}`
                : `${plural(shownLines, 'line')}${next && shownLines === lines.length ? ' so far' : ''}`
            } · Newest first`}
        {` · times in ${zoneName()}`}
        {!trace && !following && !win.until && !narrow ? ' · Paused: new lines are not added' : ''}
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
      {url ? (
        <a className="iii-cloud-linkbtn" href={url} target="_blank" rel="noreferrer">
          Open in iii cloud
          <NewTabHint />
        </a>
      ) : null}
      {narrow ? null : (
        <span className="lg-keys" aria-hidden>
          <Kbd>j</Kbd>
          <Kbd>k</Kbd> move · <Kbd>Enter</Kbd> open
        </span>
      )}
    </div>
  )

  const empty = (
    <div className="lg-empty">
      <h3>{none ? 'No logs yet' : 'No lines match'}</h3>
      <p>
        {following
          ? 'New lines that match come in here.'
          : none
            ? 'This environment has no logs yet.'
            : 'Nothing in this window passes these filters.'}
      </p>
      {filtered || custom || trace ? (
        <Button size="sm" variant="secondary" onClick={() => go({ at: 'logs', env: envId })}>
          Show every line
        </Button>
      ) : null}
    </div>
  )

  // Nothing in the window and nothing to draw: the empty panel below says it once.
  const noLines = !loading && !first.error && !rows.length && total === 0
  const linesCard = (
    <cl.Panel flush className="iii-cloud-logs-lines" aria-label="Lines" role="region">
      {first.error ? (
        <div className="iii-cloud-logs-note">
          <ErrorPanel error={first.error} action={retry} />
        </div>
      ) : loading ? (
        <div className="iii-cloud-logs-skel" aria-busy>
          {[0, 1, 2, 3, 4, 5, 6, 7].map((i) => (
            <Skeleton key={i} className="iii-cloud-logs-skel-line" />
          ))}
        </div>
      ) : rows.length ? (
        <ul className="iii-cloud-lrows" data-wrap={wrap || undefined} onKeyDown={move}>
          {list}
        </ul>
      ) : (
        empty
      )}
      {first.error || loading ? null : foot}
    </cl.Panel>
  )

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
            <h1 className="iii-cloud-sr" tabIndex={-1}>
              Logs
            </h1>
            {queryRow}
            {filters}
            {status_}
            {endedNote}
            {explore ? (
              <LogsExplore
                host={host}
                status={status}
                envId={envId}
                filter={f}
                lines={lines}
                total={total}
                more={!!next}
                loading={first.loading && !first.data}
                failed={first.error ? <ErrorPanel error={first.error} action={retry} /> : null}
                reference={referenceOf(f, serving, feed.data?.deployments)}
                narrow={narrow}
                onAround={(l) => l.time && go({ at: 'logs', env: envId, ...aroundWindow(l.time) })}
                onTrace={(l) => go({ at: 'logs', env: envId, trace: l.trace_id as string })}
              />
            ) : (
              <>
                {trace ? lanes : (first.error && hist.error) || noLines ? null : chart}
                {linesCard}
              </>
            )}
          </>
        )}
      </div>
    </>
  )
}

/** A line opened: all of it, where it came from (Facts), and what to do next (PeekActions). */
function Peek({
  host,
  status,
  line,
  number,
  sha,
  restart,
  onTrace,
  onAround,
}: {
  host: Host
  status: Status
  line: LogLine
  number: number | null
  sha?: string
  restart: Health | null
  /** Absent while a trace is the page: it is already read. */
  onTrace?: () => void
  onAround: () => void
}) {
  const copy = useCopyFlash(line.message)
  const at = line.time ? Date.parse(line.time) : 0
  // The engine restarting just before a line explains many of them: said only when health recorded it.
  const hit = restart?.events
    ?.filter((e) => e.type === 'engine_restart' && Date.parse(e.at) <= at && at - Date.parse(e.at) <= 60_000)
    .sort((a, b) => Date.parse(b.at) - Date.parse(a.at))[0]
  // A question about the line: read-only, with the line as quoted data (never a fix of some other deployment).
  const ask = () =>
    askAgent(
      host,
      status,
      `What does this ${line.level ?? 'log'} line${line.worker ? ` from ${line.worker}` : ''}${line.time ? ` at ${stamp(line.time, true)}` : ''} mean, and what should I change?`,
      'ask',
      {
        place: 'logs',
        worker: line.worker ?? undefined,
        deployment_id: line.deployment_id ?? undefined,
        excerpt: [plain(line.message)],
      },
    )
  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents lint/a11y/noStaticElementInteractions: it only keeps a click inside it from closing the row
    <div className="lg-peek" onClick={(e) => e.stopPropagation()}>
      <cl.PeekColumns>
        <div className="lg-peek-msg">
          <pre className="iii-cloud-ldetail-text">{plain(line.message)}</pre>
        </div>
        <cl.PeekColumn label="Trace">
          {line.trace_id ? <span className="iii-cloud-mono">{line.trace_id.slice(0, 8)}</span> : 'No trace'}
        </cl.PeekColumn>
        <cl.PeekColumn label="Deployment">
          {number ? (
            <span>
              {`#${number}`}
              {sha ? <span className="iii-cloud-mono">{` · ${sha.slice(0, 7)}`}</span> : null}
            </span>
          ) : (
            'Not known'
          )}
        </cl.PeekColumn>
        <cl.PeekColumn label="Worker">
          {line.worker ? (
            <span className="iii-cloud-mono">{`${line.worker}${line.group ? `, group ${line.group}` : ''}`}</span>
          ) : (
            `Source ${line.source}`
          )}
        </cl.PeekColumn>
        {line.time ? (
          <cl.PeekColumn label="Time">
            <span className="iii-cloud-mono">{`${stamp(line.time, true)} · ${utcOf(line.time)}`}</span>
          </cl.PeekColumn>
        ) : null}
        {hit && line.time ? (
          <p className="lg-peek-note">
            {`The engine restarted at ${timeOf(hit.at)}, ${at - Date.parse(hit.at) < 1000 ? 'under 1 s' : `${Math.floor((at - Date.parse(hit.at)) / 1000)} s`} before this line (health).`}
          </p>
        ) : null}
      </cl.PeekColumns>
      <cl.PeekActions>
        {line.trace_id && onTrace ? (
          <Button size="sm" variant="secondary" onClick={onTrace}>
            <Workflow aria-hidden />
            Lines of this trace
          </Button>
        ) : null}
        {line.time ? (
          <Button size="sm" variant="secondary" onClick={onAround}>
            <Clock aria-hidden />
            Around this line
          </Button>
        ) : null}
        {canOpenChat(host) ? (
          <Button size="sm" variant="secondary" onClick={() => void ask()}>
            <Bot aria-hidden />
            Ask your agent about it
          </Button>
        ) : null}
        <Button size="sm" variant="secondary" onClick={copy.copy}>
          <Copy aria-hidden />
          {copy.state === 'copied' ? 'Copied' : 'Copy line'}
        </Button>
      </cl.PeekActions>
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
    <cl.Panel
      className="iii-cloud-trace"
      title={`Trace ${trace.slice(0, 8)}`}
      aria-label="The trace"
      role="region"
      end={
        <>
          <span className="iii-cloud-desc">
            {`${stamp(new Date(start).toISOString(), true)} → ${same ? timeOf(new Date(end).toISOString(), true) : stamp(new Date(end).toISOString(), true)} · ${spanOf(span)} · ${plural(lanes.length, 'worker')} · ${plural(lines.length, 'line')}${more ? ' so far' : ''}`}
          </span>
          <button type="button" className="iii-cloud-linkbtn" onClick={onBack}>
            Back to every line
          </button>
        </>
      }
    >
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
    </cl.Panel>
  )
}
