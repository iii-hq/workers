// Logs, second view (Explore): the lines the page read, grouped into patterns on the page (the console computes them
// the same way). Each pattern says how many lines it has, its level, its workers and when it was first and last seen,
// and is NEW SINCE #N when none of the lines before the live deployment went live had it. Counts are of the lines
// read, and the page says so when they are a sample. A pattern opens its lines.

import { Button, Eyebrow, type Host, Skeleton } from '@iii-dev/console-ui'
import { Clock, Workflow, X } from '@iii-workers/icons'
import { type ReactNode, useMemo, useState } from 'react'
import { useCloud } from './api'
import * as cl from './cloud'
import type { LogLine } from './follow'
import { compact, dayOf, logsQuery, plain, stamp, timeOf } from './loglines'
import { plural } from './model'
import { buckets, newSince, type Pattern, PLACEHOLDER, patternsOf, sampleNote } from './patterns'
import type { LogsFilter } from './route'
import type { CloudDeployment, CloudLogPage, Status } from './types'

/** The lines the Lines tab shows at first and adds with each Show more. */
const SHOW = 100
const WORDS: Record<string, string> = { error: 'error', warn: 'warn', info: 'info', debug: 'debug' }

type Tab = 'patterns' | 'lines'

/** The pattern's words with its placeholders drawn apart (`<n>`, `<id>`…). */
const Template = ({ text }: { text: string }) => (
  <span className="lx-template">
    {text.split(PLACEHOLDER).map((part, i) =>
      PLACEHOLDER.test(part) ? (
        <span key={i} className="lx-mask">
          {part}
        </span>
      ) : (
        part
      ),
    )}
  </span>
)

/** The deployment the stamp counts from: the one the filter names, else the one that serves; its time is when it went live. */
export function referenceOf(
  f: LogsFilter,
  serving: { number: number; since: string } | null,
  deployments: readonly CloudDeployment[] | undefined,
): { number: number; since: string } | null {
  if (f.deploy) {
    const d = deployments?.find((x) => x.id === f.deploy)
    return d ? { number: d.number, since: d.finished_at ?? d.created_at } : null
  }
  return serving
}

export function LogsExplore({
  host,
  status,
  envId,
  filter,
  lines,
  total,
  more,
  loading,
  failed,
  reference,
  narrow,
  onAround,
  onTrace,
}: {
  host: Host
  status: Status
  envId: string
  filter: LogsFilter
  /** The lines the page read, newest first. */
  lines: LogLine[]
  /** How many lines the window holds, when known. */
  total: number | null
  /** There are older lines not read yet. */
  more: boolean
  loading: boolean
  /** A failed read, drawn as the page does. */
  failed: ReactNode
  reference: { number: number; since: string } | null
  narrow: boolean
  onAround: (l: LogLine) => void
  onTrace: (l: LogLine) => void
}) {
  const [tab, setTab] = useState<Tab>('patterns')
  const [picked, setPicked] = useState<string | null>(null)
  const [limit, setLimit] = useState(SHOW)
  const [open, setOpen] = useState<string | null>(null)

  const patterns = useMemo(() => patternsOf(lines), [lines])
  // The lines before the deployment went live, read with the same filters (but its window): what a pattern must lack to be new.
  const kept = !!reference && Date.parse(reference.since) > Date.now() - 7 * 86_400_000
  const { deploy: _d, period: _p, since: _s, until: _u, ...same } = filter
  const before = useCloud<CloudLogPage>(
    host,
    status,
    envId,
    kept && reference && lines.length ? `/logs${logsQuery(same, { until: reference.since })}` : null,
  )
  const fresh = useMemo(
    () => (reference && before.data ? newSince(patterns, before.data.lines) : null),
    [patterns, before.data, reference],
  )
  const note = sampleNote(lines.length, total)
  const pick = picked ? patterns.find((p) => p.key === picked) : undefined
  const listed = pick ? pick.lines : lines
  const newCount = fresh?.size ?? 0
  // What the counts count: all the lines of the window, or the newest ones read (a sample says so).
  const say =
    total === null ? `Counts in the ${plural(lines.length, 'line')} read` : `Counts in all ${compact(total)} lines`
  // The span the bars cover: from the oldest line read to the newest, so a pattern's shape shows.
  const times = lines.flatMap((l) => (l.time ? [Date.parse(l.time)] : []))
  const span = { from: Math.min(...times), to: Math.max(...times) + 1 }

  const tabs = (
    <cl.FilterTabs
      variant="line"
      label="Explore"
      value={tab}
      onChange={setTab}
      options={[
        { value: 'patterns', label: 'Patterns', count: patterns.length },
        { value: 'lines', label: 'Lines', count: listed.length },
      ]}
    />
  )

  const body = failed ? (
    <div className="lx-note">{failed}</div>
  ) : loading && !lines.length ? (
    <ul className="lx-patterns" aria-busy="true" aria-label="Reading the lines">
      {[0, 1, 2, 3].map((n) => (
        <li key={n} className="lx-skel">
          <Skeleton className="lx-skel-level" />
          <span className="lx-what">
            <Skeleton className="lx-skel-line" />
            <Skeleton className="lx-skel-line lx-skel-sub" />
          </span>
        </li>
      ))}
    </ul>
  ) : !lines.length ? (
    <div className="lg-empty">
      <h3>No lines to group</h3>
      <p>Nothing in this window passes these filters, so there is no pattern to show.</p>
    </div>
  ) : tab === 'patterns' ? (
    <>
      <div className="lx-head lx-head-patterns" aria-hidden>
        <Eyebrow>Level</Eyebrow>
        <Eyebrow>Pattern</Eyebrow>
        <Eyebrow className="lx-head-end">Lines</Eyebrow>
        <Eyebrow>Over time</Eyebrow>
        <Eyebrow className="lx-head-end">Since</Eyebrow>
      </div>
      <ul className="lx-patterns" aria-label="Patterns">
        {patterns.map((p) => (
          <PatternRow
            key={p.key}
            p={p}
            span={span}
            narrow={narrow}
            before={fresh && reference && !fresh.has(p.key) ? `before #${reference.number}` : null}
            stamp={fresh?.has(p.key) && reference ? `New since #${reference.number}` : null}
            onOpen={() => {
              setPicked(p.key)
              setTab('lines')
              setLimit(SHOW)
            }}
          />
        ))}
      </ul>
    </>
  ) : (
    <>
      {pick ? (
        <div className="lx-picked">
          <span>Pattern</span>
          <Template text={pick.template} />
          <button type="button" className="lx-x" aria-label="Show every line again" onClick={() => setPicked(null)}>
            <X aria-hidden />
          </button>
        </div>
      ) : null}
      <div className="lx-head lx-head-lines" aria-hidden>
        <Eyebrow>Time</Eyebrow>
        <Eyebrow>Level</Eyebrow>
        <Eyebrow>Worker</Eyebrow>
        <Eyebrow>Message</Eyebrow>
      </div>
      <ul className="lx-lines" aria-label="Lines">
        {listed.slice(0, limit).map((l, i) => {
          const key = `${l.time ?? ''}#${i}`
          const isOpen = open === key
          return (
            <li key={key} className="lx-line" data-open={isOpen || undefined} data-level={l.level}>
              <button
                type="button"
                className="lx-line-btn"
                aria-expanded={isOpen}
                onClick={() => setOpen(isOpen ? null : key)}
              >
                <span className="lg-time">{l.time ? timeOf(l.time) : ''}</span>
                <span className="lg-lvl" data-level={l.level}>
                  {WORDS[l.level ?? 'info'] ?? l.level}
                </span>
                {l.worker ? <cl.Chip>{l.worker}</cl.Chip> : <span />}
                <span className="lx-msg">{plain(l.message)}</span>
              </button>
              {isOpen ? (
                <div className="lx-open">
                  <pre className="iii-cloud-ldetail-text">{plain(l.message)}</pre>
                  <cl.PeekActions>
                    {l.trace_id ? (
                      <Button size="sm" variant="secondary" onClick={() => onTrace(l)}>
                        <Workflow aria-hidden />
                        Lines of this trace
                      </Button>
                    ) : null}
                    {l.time ? (
                      <Button size="sm" variant="secondary" onClick={() => onAround(l)}>
                        <Clock aria-hidden />
                        Around this line
                      </Button>
                    ) : null}
                  </cl.PeekActions>
                </div>
              ) : null}
            </li>
          )
        })}
      </ul>
    </>
  )

  return (
    <cl.Panel flush className="lx" aria-label="Explore" role="region">
      <div className="lx-bar">
        {tabs}
        <span className="lx-say">
          {[newCount && reference ? `${newCount} new since #${reference.number}` : null, note ?? say]
            .filter(Boolean)
            .join(' · ')}
        </span>
      </div>
      {body}
      <div className="lg-foot">
        <span className="iii-cloud-grow">
          {`${plural(patterns.length, 'pattern')} in ${plural(lines.length, 'line')}`}
          {note && more ? ' · Older lines are not read' : ''}
          {reference && !kept
            ? ` · #${reference.number} went live before the 7 days iii cloud keeps, so nothing is marked new`
            : ''}
        </span>
        {tab === 'lines' && listed.length > limit ? (
          <Button size="sm" variant="secondary" onClick={() => setLimit(limit + SHOW)}>
            Show more
          </Button>
        ) : null}
      </div>
    </cl.Panel>
  )
}

function PatternRow({
  p,
  span,
  narrow,
  stamp: fresh,
  before,
  onOpen,
}: {
  p: Pattern
  span: { from: number; to: number }
  narrow: boolean
  stamp: string | null
  /** "before #38": it was there when that deployment went live. */
  before: string | null
  onOpen: () => void
}) {
  const level = p.head.level ?? 'info'
  const seen =
    p.first && p.last
      ? p.first === p.last
        ? `${dayOf(p.first)} ${timeOf(p.first)}`
        : `${stamp(p.first)} → ${dayOf(p.first) === dayOf(p.last) ? timeOf(p.last) : stamp(p.last)}`
      : ''
  const bars = buckets(p.lines, span.from, span.to)
  const top = Math.max(1, ...bars)
  return (
    <li className="lx-pattern" data-level={level}>
      <button
        type="button"
        className="lx-pattern-btn"
        onClick={onOpen}
        aria-label={`Open the ${plural(p.lines.length, 'line')} of this pattern`}
      >
        <span className="lx-level" data-level={level}>
          {WORDS[level] ?? level}
        </span>
        <span className="lx-what">
          <Template text={p.template} />
          <span className="lx-faint">{[p.workers.join(' · ') || p.head.source, seen].filter(Boolean).join(' · ')}</span>
        </span>
        <span className="lx-count">{p.lines.length}</span>
        {narrow ? null : (
          <span className="lx-spark" role="img" aria-label={`Lines over time: ${p.lines.length}`}>
            {bars.map((n, i) => (
              <span
                key={i}
                style={{ height: `${n ? Math.max(12, (n / top) * 100) : 4}%` }}
                data-on={n ? '' : undefined}
              />
            ))}
          </span>
        )}
        <span className="lx-since">
          {fresh ? (
            <cl.Stamp tone="warn">{fresh}</cl.Stamp>
          ) : before ? (
            <span className="lx-faint">{before}</span>
          ) : null}
        </span>
      </button>
    </li>
  )
}
