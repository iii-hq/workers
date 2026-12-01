import { Button, EmptyState, Input, Panel, PanelHeader, SegmentedControl, Select, Skeleton } from '@iii-dev/console-ui'
import { Pause, Play, Search, X } from 'lucide-react'
import { Fragment, type ReactNode, useEffect, useMemo, useRef, useState } from 'react'
import { useCloud } from './api'
import { clock } from './asked'
import { servingOf, useDeployments } from './EnvOverview'
import { ENDED, follow, type LogEvent, type LogLine } from './follow'
import { useStale } from './hub'
import {
  dayOf,
  keeps,
  type Lane,
  lanesOf,
  lineKey,
  logsQuery,
  offsetOf,
  plain,
  spanOf,
  stamp,
  ticksOf,
  tickWords,
  timeOf,
  utcOf,
  windowOf,
  zoneName,
} from './loglines'
import { envPageUrl, plural } from './model'
import { Dot, ErrorPanel, NewTabHint, Notice, PathBar, StaleNotice } from './parts'
import { type AreaProps, LOG_LEVELS, LOG_SOURCES, type LogsFilter, pathOf, type RouteAt } from './route'
import type { CloudLogPage, Health, LogHistogram } from './types'

type Props = AreaProps<RouteAt<'logs'>> & {
  /** What stands in for the page while the environment is not ready to read (switching, deleted). */
  blocked: ReactNode
}

const MAX_LIVE = 500
const ALL = 'all'

type Live = { id: number; line?: LogLine; missed?: number }
type Row = { key: string; line?: LogLine; missed?: number }

const LEVEL_LABEL = { debug: 'All levels', info: 'Info and above', warn: 'Warnings and errors', error: 'Errors only' }
const strip = (route: RouteAt<'logs'>): LogsFilter => {
  const { at: _at, env: _env, ...f } = route
  return f
}
const sum = (b: LogHistogram['buckets'], k: 'error' | 'warn' | 'info' | 'debug') =>
  b.reduce((n, x) => n + (x[k] ?? 0), 0)
/** The bucket's size in words; iii cloud picks it to fit about 24 buckets, so it is rarely round. */
const stepWords = (s: number) =>
  s >= 5400 ? `${Math.round(s / 3600)} hours` : s >= 2700 ? 'hour' : s >= 90 ? `${Math.round(s / 60)} min` : `${s} s`
/** `07:55` when the seconds are zero, else `07:55:51`. */
const brief = (iso: string) => timeOf(iso).replace(/:00$/, '')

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

  // The window is made when the filter changes, not on the clock: the page never rereads by itself.
  const win = useMemo(
    () => windowOf(f, Date.now(), serving?.since ?? null),
    [f.since, f.until, f.trace, f.period, f.deploy, serving?.since],
  )
  const query = logsQuery(f, win)
  const first = useCloud<CloudLogPage>(host, status, envId, blocked ? null : `/logs${query}`)
  const hist = useCloud<LogHistogram>(host, status, envId, blocked || trace ? null : `/logs/histogram${query}`)
  const health = useCloud<Health>(host, status, envId, blocked ? null : '/health')

  // Older pages: one cursor at a time, each page kept (they reset with the query).
  const [more, setMore] = useState<{ key: string; pages: CloudLogPage[]; asking: string | null }>({
    key: '',
    pages: [],
    asking: null,
  })
  const older = more.key === query ? more : { key: query, pages: [], asking: null }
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
  const [ended, setEnded] = useState<string | null>(null)
  const worker = f.worker
  useEffect(() => {
    if (!following) return
    first.refetch()
    return follow<LogEvent>(host, { fn: 'logs', environment_id: envId, ...(worker ? { worker } : {}) }, (e) => {
      if (e.type === 'line' && e.line) addLive({ line: e.line })
      else if (e.type === 'gap') addLive({ missed: e.missed ?? 0 })
      else if (e.type === 'end') {
        setEnded(e.reason ?? 'stream_ended')
        setFollowing(false)
      }
    })
  }, [host, envId, following, worker])
  const start = () => {
    setEnded(null)
    setFollowing(true)
  }

  const [open, setOpen] = useState<string | null>(null)
  const [text, setText] = useState(f.q ?? '')
  useEffect(() => setText(f.q ?? ''), [f.q])
  const [copied, setCopied] = useState(false)
  useEffect(() => setCopied(false), [trace])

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
  const lastPushed = kept.find((i) => i.line?.time)?.line?.time

  const asOf = readAt ? <span className="iii-cloud-desc">as of {clock(readAt)}</span> : null
  const followButton = following ? (
    <Button size="sm" variant="secondary" aria-pressed title="Stop following" onClick={() => setFollowing(false)}>
      <Dot tone="ok" />
      Following live
    </Button>
  ) : (
    <Button
      size="sm"
      variant="secondary"
      disabled={!!win.until}
      title={win.until ? 'A past window has nothing new to follow' : undefined}
      onClick={start}
    >
      <Play />
      Follow
    </Button>
  )

  const deployOptions = useMemo(() => {
    const seen = new Map<string, number>()
    for (const d of status.deploys) if (d.environment_id === envId) seen.set(d.id, d.number)
    for (const d of feed.data?.deployments ?? []) seen.set(d.id, d.number)
    if (f.deploy && !seen.has(f.deploy)) seen.set(f.deploy, -1)
    return [...seen].sort((a, b) => b[1] - a[1]).slice(0, 20)
  }, [status.deploys, feed.data, envId, f.deploy])

  const period = f.period ?? (f.deploy ? '7d' : '3d')
  const custom = !!(f.since || f.until)
  const url = env ? envPageUrl(status, 'logs', env.name) : null
  const buckets = hist.data?.buckets
  const total = buckets
    ? (['error', 'warn', 'info', 'debug'] as const)
        .filter((k) => LOG_LEVELS.indexOf(k) >= LOG_LEVELS.indexOf(f.level ?? 'debug'))
        .reduce((n, k) => n + sum(buckets, k), 0)
    : null
  const filtered = !!(f.q || f.level || f.source || f.worker || f.deploy)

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
    chip(
      'window',
      `${f.since ? `${dayOf(f.since)} ${brief(f.since)}` : 'Before'} – ${f.until ? (!f.since || dayOf(f.until) !== dayOf(f.since) ? `${dayOf(f.until)} ` : '') + brief(f.until) : 'now'}`,
      'Remove the time window',
      () => set({ since: undefined, until: undefined }),
    )
  if (f.worker) chip('worker', `worker ${f.worker}`, 'Remove the worker filter', () => set({ worker: undefined }))

  const select = (
    label: string,
    value: string,
    options: { value: string; label: string }[],
    onChange: (v: string) => void,
    on: boolean,
  ) => (
    // biome-ignore lint/a11y/noLabelWithoutControl: the Select inside is the control; a bare span would lose the click-to-open
    <label className="iii-cloud-logs-field" data-on={on || undefined}>
      {narrow ? null : <span className="iii-cloud-faint">{label}</span>}
      <Select appearance="inline" showChevron aria-label={label} value={value} options={options} onChange={onChange} />
    </label>
  )
  const filters = (
    <div className="iii-cloud-logs-filters">
      {narrow ? null : chips}
      <span className="iii-cloud-logs-search">
        <Search aria-hidden />
        <Input
          aria-label="Search the lines"
          placeholder={trace ? 'Search this trace' : 'Search the lines'}
          value={text}
          onChange={setText}
          onKeyDown={(e) => {
            if (e.key === 'Enter') set({ q: text.trim() || undefined })
          }}
          onBlur={() => text.trim() !== (f.q ?? '') && set({ q: text.trim() || undefined })}
        />
      </span>
      {narrow ? (
        <div className="iii-cloud-logs-scroll">
          {chips}
          {select(
            'Level',
            f.level ?? ALL,
            [
              { value: ALL, label: 'All levels' },
              ...LOG_LEVELS.slice(1).map((l) => ({ value: l, label: LEVEL_LABEL[l] })),
            ],
            (v) => set({ level: v === ALL ? undefined : (v as LogsFilter['level']) }),
            !!f.level,
          )}
          {trace
            ? null
            : select(
                'Period',
                custom ? '' : period,
                [
                  ...(serving ? [{ value: 'live', label: `Since #${serving.number} went live` }] : []),
                  { value: '1h', label: 'Last hour' },
                  { value: '24h', label: 'Last 24 hours' },
                  { value: '3d', label: 'Last 3 days' },
                  { value: '7d', label: 'Last 7 days' },
                ],
                (v) => set({ period: v as LogsFilter['period'], since: undefined, until: undefined }),
                !custom,
              )}
          {select(
            'Source',
            f.source ?? ALL,
            [{ value: ALL, label: 'All sources' }, ...LOG_SOURCES.map((s) => ({ value: s, label: s }))],
            (v) => set({ source: v === ALL ? undefined : (v as LogsFilter['source']) }),
            !!f.source,
          )}
          {select(
            'Deploy',
            f.deploy ?? ALL,
            [
              { value: ALL, label: 'All deployments' },
              ...deployOptions.map(([id, n]) => ({ value: id, label: n > 0 ? `#${n}` : 'A deployment' })),
            ],
            (v) => set({ deploy: v === ALL ? undefined : v }),
            !!f.deploy,
          )}
        </div>
      ) : (
        <>
          {select(
            'Level',
            f.level ?? ALL,
            [
              { value: ALL, label: 'All levels' },
              ...LOG_LEVELS.slice(1).map((l) => ({ value: l, label: LEVEL_LABEL[l] })),
            ],
            (v) => set({ level: v === ALL ? undefined : (v as LogsFilter['level']) }),
            !!f.level,
          )}
          {select(
            'Source',
            f.source ?? ALL,
            [{ value: ALL, label: 'All sources' }, ...LOG_SOURCES.map((s) => ({ value: s, label: s }))],
            (v) => set({ source: v === ALL ? undefined : (v as LogsFilter['source']) }),
            !!f.source,
          )}
          {select(
            'Deploy',
            f.deploy ?? ALL,
            [
              { value: ALL, label: 'All deployments' },
              ...deployOptions.map(([id, n]) => ({ value: id, label: n > 0 ? `#${n}` : 'A deployment' })),
            ],
            (v) => set({ deploy: v === ALL ? undefined : v }),
            !!f.deploy,
          )}
        </>
      )}
    </div>
  )

  // ---- the page's cards ----
  const histogram = hist.data?.buckets.length ? (
    <Histogram
      data={hist.data}
      level={f.level}
      serving={serving ? { number: serving.number, since: serving.since } : null}
      narrow={narrow}
      selected={custom ? { since: f.since, until: f.until } : null}
      onLevel={(level) => set({ level })}
      onBar={(since, until) => set({ since, until, period: undefined })}
      period={
        narrow ? null : (
          <SegmentedControl
            variant="radio"
            aria-label="Period"
            value={custom ? '' : period}
            options={[
              ...(serving
                ? [{ value: 'live', label: `Since #${serving.number} went live`, icon: false as const }]
                : []),
              { value: '1h', label: 'Last hour', icon: false as const },
              { value: '24h', label: '24 h', icon: false as const },
              { value: '3d', label: '3 days', icon: false as const },
              { value: '7d', label: '7 days', icon: false as const },
            ]}
            onChange={(v) => set({ period: v as LogsFilter['period'], since: undefined, until: undefined })}
          />
        )
      }
    />
  ) : null

  const lanes =
    trace && lines.length ? (
      <TraceCard trace={trace} lines={lines} more={!!next} onBack={() => set({ trace: undefined })} />
    ) : null

  const t0 = lines[0]?.time ? Date.parse(lines[0].time) : 0
  const loading = first.loading && !first.data
  const firstDay = narrow && lines[0]?.time ? dayOf(lines[0].time) : null
  let day = firstDay ?? ''
  const list = rows.map((r) => {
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
    const heading = narrow && l.time && dayOf(l.time) !== day ? (day = dayOf(l.time)) : null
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
          <span className="iii-cloud-lrow-time iii-cloud-mono">
            {l.time ? (narrow ? timeOf(l.time, !!trace) : trace ? timeOf(l.time, true) : stamp(l.time)) : ''}
          </span>
          <span className="iii-cloud-lrow-lvl">
            <Dot tone={l.level === 'error' ? 'alert' : l.level === 'warn' ? 'warn' : 'ghost'} />
            {l.level ?? 'info'}
          </span>
          <span className="iii-cloud-lrow-worker">{l.worker ?? l.source ?? ''}</span>
          <span className="iii-cloud-lrow-msg">
            <button type="button" className="iii-cloud-lrow-btn iii-cloud-mono" aria-expanded={isOpen}>
              {plain(l.message)}
            </button>
            {l.trace_id && !trace ? (
              <button
                type="button"
                className="iii-cloud-lrow-trace"
                aria-label={`Open trace ${l.trace_id.slice(0, 8)}`}
                onClick={(e) => {
                  e.stopPropagation()
                  go({ at: 'logs', env: envId, trace: l.trace_id as string })
                }}
              >
                {`trace ${l.trace_id.slice(0, 8)}`}
              </button>
            ) : null}
          </span>
          <span className="iii-cloud-lrow-dep iii-cloud-mono">{trace ? offsetOf(t - t0) : dep ? `#${dep}` : ''}</span>
          {isOpen ? (
            <LineDetail
              line={l}
              number={dep}
              sha={status.deploys.find((d) => d.id === l.deployment_id)?.commit.sha}
              restart={health.data}
              onAround={() => {
                const at = Date.parse(l.time as string)
                go({
                  at: 'logs',
                  env: envId,
                  since: new Date(at - 60_000).toISOString(),
                  until: new Date(at + 60_000).toISOString(),
                })
              }}
              onWorker={() => set({ worker: l.worker as string })}
              onTrace={() => go({ at: 'logs', env: envId, trace: l.trace_id as string })}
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
        detail={ENDED[ended] ?? `iii cloud ended the stream (${ended}).`}
        action={
          <Button size="sm" variant="secondary" onClick={start}>
            Follow again
          </Button>
        }
      />
    ) : null

  const foot = (
    <div className="iii-cloud-depfoot iii-cloud-logs-foot">
      {next ? (
        <Button
          size="sm"
          variant="secondary"
          disabled={!!older.asking}
          onClick={() => setMore({ ...older, asking: next })}
        >
          Older
        </Button>
      ) : null}
      <span className="iii-cloud-grow">
        {trace
          ? `${plural(lines.length, 'line')}${next ? ' so far' : filtered ? ' of this trace' : ': all of this trace'}`
          : total !== null && lines.length < total
            ? `${lines.length} of ${plural(total, 'line')}`
            : `${plural(lines.length, 'line')}${next ? ' so far' : ''}`}
      </span>
      {trace ? (
        <button
          type="button"
          className="iii-cloud-linkbtn"
          onClick={() => {
            void navigator.clipboard?.writeText(trace)
            setCopied(true)
          }}
        >
          {copied ? 'Copied' : 'Copy the trace id'}
        </button>
      ) : url ? (
        <a className="iii-cloud-link" href={url} target="_blank" rel="noreferrer">
          These lines in iii cloud
          <NewTabHint />
        </a>
      ) : null}
    </div>
  )

  const linesCard = (
    <Panel className="iii-cloud-panel iii-cloud-logs-lines" aria-label="Lines" role="region">
      <PanelHeader className="iii-cloud-panel-head iii-cloud-logs-head">
        <span>{firstDay ?? 'Lines'}</span>
        <span className="iii-cloud-desc">
          {trace ? 'the whole trace, oldest first' : 'newest first'}
          {narrow && !trace ? '' : ` · ${trace ? 'every level' : `your time (${zoneName()})`}`}
        </span>
        <span className="iii-cloud-grow" />
        {narrow ? null : (
          <span className="iii-cloud-desc">{trace ? 'since the request' : 'A line opens with all of it'}</span>
        )}
      </PanelHeader>
      {first.error ? (
        <div className="iii-cloud-logs-note">
          <ErrorPanel error={first.error} />
        </div>
      ) : loading ? (
        <div className="iii-cloud-logs-note">
          <Skeleton className="iii-cloud-skeleton-row" />
        </div>
      ) : rows.length ? (
        <ul className="iii-cloud-lrows">{list}</ul>
      ) : (
        <EmptyState
          compact
          title="No lines match"
          description={
            following ? 'New lines that match come in here.' : 'Nothing in this window passes these filters.'
          }
          action={
            filtered || custom || trace
              ? { label: 'Show every line', onClick: () => go({ at: 'logs', env: envId }) }
              : undefined
          }
        />
      )}
      {first.error || loading ? null : foot}
    </Panel>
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
            ? `iii cloud isn't answering · ${lastPushed ? `last line ${timeOf(lastPushed)}` : 'no line yet'}`
            : following
              ? `live from iii cloud · ${lastPushed ? `last line ${timeOf(lastPushed)}` : 'waiting for a line'}`
              : ended
                ? (ENDED[ended] ?? 'iii cloud ended the stream.')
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
      <PathBar
        path={pathOf(route, status, narrow)}
        status={status}
        route={route}
        go={go}
        narrow={narrow}
        rule
        end={
          <>
            {narrow ? null : followButton}
            {asOf}
          </>
        }
      >
        {null}
      </PathBar>
      <div className="iii-cloud-body iii-cloud-mng iii-cloud-scroll" data-page="logs">
        {blocked ?? (
          <>
            {stale ? <StaleNotice host={host} status={status} /> : null}
            {filters}
            {endedNote}
            {trace ? lanes : histogram}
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
  onAround,
  onWorker,
  onTrace,
}: {
  line: LogLine
  number: number | null
  sha?: string
  restart: Health | null
  onAround: () => void
  onWorker: () => void
  onTrace: () => void
}) {
  const at = line.time ? Date.parse(line.time) : 0
  // The engine restarting just before a line explains many of them: said only when health recorded it.
  const hit = restart?.events
    ?.filter((e) => e.type === 'engine_restart' && Date.parse(e.at) <= at && at - Date.parse(e.at) <= 60_000)
    .sort((a, b) => Date.parse(b.at) - Date.parse(a.at))[0]
  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents lint/a11y/noStaticElementInteractions: it only keeps a click inside it from closing the row
    <div className="iii-cloud-ldetail" onClick={(e) => e.stopPropagation()}>
      <span className="iii-cloud-mono iii-cloud-ldetail-text">{line.message}</span>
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
            Trace{' '}
            <button type="button" className="iii-cloud-linkbtn iii-cloud-mono" onClick={onTrace}>
              {line.trace_id.slice(0, 8)}
            </button>
          </span>
        ) : (
          <span>No trace</span>
        )}
      </span>
      <span className="iii-cloud-ldetail-acts">
        {line.time ? (
          <Button size="sm" variant="secondary" onClick={onAround}>
            Lines around it
          </Button>
        ) : null}
        {line.worker ? (
          <Button size="sm" variant="secondary" onClick={onWorker}>
            {`Only ${line.worker}`}
          </Button>
        ) : null}
        {hit && line.time ? (
          <span className="iii-cloud-desc">
            {`The engine restarted at ${timeOf(hit.at)}, ${at - Date.parse(hit.at) < 1000 ? 'under 1 s' : `${Math.floor((at - Date.parse(hit.at)) / 1000)} s`} before this line (health).`}
          </span>
        ) : null}
      </span>
    </div>
  )
}

/** Lines per bucket, the errors at the top of each bar; the serving deployment's mark; a bar filters to its span. */
function Histogram({
  data,
  level,
  serving,
  narrow,
  selected,
  period,
  onLevel,
  onBar,
}: {
  data: LogHistogram
  level: LogsFilter['level']
  serving: { number: number; since: string } | null
  narrow: boolean
  selected: { since?: string; until?: string } | null
  period: ReactNode
  onLevel: (l: LogsFilter['level']) => void
  onBar: (since: string, until: string) => void
}) {
  const [hover, setHover] = useState<number | null>(null)
  const b = data.buckets
  const step = data.step_seconds * 1000
  const from = Date.parse(b[0].start)
  const span = b.length * step
  const kinds = (['error', 'warn', 'info', 'debug'] as const).filter(
    (k) => LOG_LEVELS.indexOf(k) >= LOG_LEVELS.indexOf(level ?? 'debug'),
  )
  const sumOf = (x: LogHistogram['buckets'][number]) => kinds.reduce((n, k) => n + (x[k] ?? 0), 0)
  const top = Math.max(1, ...b.map(sumOf))
  const errors = sum(b, 'error')
  const warns = sum(b, 'warn')
  const infos = sum(b, 'info') + sum(b, 'debug')
  const pct = (t: number) => ((t - from) / span) * 100
  const marker =
    serving && Date.parse(serving.since) > from && Date.parse(serving.since) < from + span
      ? pct(Date.parse(serving.since))
      : null
  // Day labels at the person's midnights, the first bar's start, and now.
  const days: { left: number; text: string }[] = [
    { left: 0, text: narrow ? `${dayOf(b[0].start)} ${brief(b[0].start)}` : dayOf(b[0].start) },
  ]
  for (const d = new Date(from); ; ) {
    d.setHours(24, 0, 0, 0)
    if (d.getTime() >= from + span) break
    const left = pct(d.getTime())
    if (!narrow && left > 8 && left < 80) days.push({ left, text: dayOf(d.toISOString()) })
  }
  const tipFor = (i: number) => {
    const x = b[i]
    const end = new Date(Date.parse(x.start) + step).toISOString()
    const parts = [x.error ? plural(x.error, 'error') : null, x.warn ? plural(x.warn, 'warning') : null].filter(Boolean)
    if (kinds.includes('info') && x.info) parts.push(`${x.info} info`)
    return { head: `${dayOf(x.start)} ${brief(x.start)}–${brief(end)}`, body: parts.join(' · ') || 'no lines' }
  }
  const tip = hover === null ? null : tipFor(hover)
  const caption = (
    <span>
      {errors && level !== 'error' ? (
        <button type="button" className="iii-cloud-linkbtn iii-cloud-alert-text" onClick={() => onLevel('error')}>
          {plural(errors, 'error')}
        </button>
      ) : errors ? (
        <span className="iii-cloud-alert-text">{plural(errors, 'error')}</span>
      ) : (
        'no errors'
      )}
      {kinds.includes('warn') ? ` · ${plural(warns, 'warning')}` : ''}
      {kinds.includes('info') ? ` · ${plural(infos, 'info line')}` : ''}
      {narrow ? null : (
        <span className="iii-cloud-faint">
          {` · per ${stepWords(data.step_seconds)}, ${dayOf(b[0].start)} ${brief(b[0].start)} to now${kinds.includes('info') ? '' : ' · info lines hidden'}`}
        </span>
      )}
    </span>
  )
  return (
    <Panel className="iii-cloud-panel iii-cloud-hist" aria-label="Lines per hour" role="region">
      <PanelHeader className="iii-cloud-panel-head iii-cloud-logs-head">
        {caption}
        <span className="iii-cloud-grow" />
        {period}
      </PanelHeader>
      <div className="iii-cloud-hist-body">
        {/* biome-ignore lint/a11y/useSemanticElements: <fieldset> would add its own border, padding and min-width */}
        <div className="iii-cloud-hist-bars" role="group" aria-label={`Lines per ${stepWords(data.step_seconds)}`}>
          {b.map((x, i) => {
            const n = sumOf(x)
            const on =
              hover === i ||
              (selected?.since === x.start && selected.until === new Date(Date.parse(x.start) + step).toISOString())
            return (
              <button
                key={x.start}
                type="button"
                className="iii-cloud-hist-bar"
                data-on={on || undefined}
                aria-label={`${tipFor(i).head}: ${tipFor(i).body}`}
                onMouseEnter={() => setHover(i)}
                onMouseLeave={() => setHover(null)}
                onFocus={() => setHover(i)}
                onBlur={() => setHover(null)}
                onClick={() => onBar(x.start, new Date(Date.parse(x.start) + step).toISOString())}
              >
                {n ? (
                  <span className="iii-cloud-hist-fill" style={{ height: `${Math.max(5, (n / top) * 100)}%` }}>
                    {x.error ? (
                      <span className="iii-cloud-hist-err" style={{ height: `${Math.max(8, (x.error / n) * 100)}%` }} />
                    ) : null}
                  </span>
                ) : (
                  <span className="iii-cloud-hist-zero" />
                )}
              </button>
            )
          })}
          {marker !== null && serving ? (
            <span
              className="iii-cloud-hist-mark"
              data-flip={marker > 75 ? '' : undefined}
              style={{ left: `${marker}%` }}
            >
              <span>{`#${serving.number} live · ${brief(serving.since)}`}</span>
            </span>
          ) : null}
          {tip && hover !== null && !narrow ? (
            <span
              className="iii-cloud-hist-tip"
              role="tooltip"
              style={{ left: `${Math.min(((hover + 1) / b.length) * 100, 80)}%` }}
            >
              <b>{tip.head}</b>
              <br />
              {tip.body}
              <br />
              <span className="iii-cloud-hist-tipnote">{`Click to read only ${stepWords(data.step_seconds) === 'hour' ? 'this hour' : `these ${stepWords(data.step_seconds)}`}`}</span>
            </span>
          ) : null}
        </div>
        <div className="iii-cloud-hist-axis" aria-hidden>
          {days.map((d, i) => (
            <span key={d.text} style={i ? { left: `${d.left}%` } : { left: 0 }}>
              {d.text}
            </span>
          ))}
          <span style={{ right: 0 }}>
            {narrow ? 'now' : `now · ${stamp(new Date().toISOString()).replace(/:\d\d$/, '')}`}
          </span>
        </div>
      </div>
    </Panel>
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
