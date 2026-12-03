import { Panel, PanelHeader, Skeleton } from '@iii-dev/console-ui'
import { type KeyboardEvent, type PointerEvent, type ReactNode, useEffect, useRef, useState } from 'react'
import { axisTicks, barAt, barsWindow, brief, dayOf, rangeWords, stamp, stepWords, sum } from './loglines'
import { plural } from './model'
import { LOG_LEVELS, type LogsFilter } from './route'
import type { LogHistogram } from './types'

type Level = LogsFilter['level']
const KINDS = ['error', 'warn', 'info', 'debug'] as const

/** The levels a filter lets through: the chart counts only those. */
export const kindsOf = (level: Level) =>
  KINDS.filter((k) => LOG_LEVELS.indexOf(k) >= LOG_LEVELS.indexOf(level ?? 'debug'))

/**
 * The lines of the page's filters counted by level over time: a bar per bucket, the errors at the top of it. The
 * time is picked on the bars themselves: a drag across them reads that window, a bar alone reads its own span (a
 * touch or a key does the same; Shift and the arrows span). The page reads the new window when `onRange` says it.
 */
export function LogsChart({
  data,
  loading,
  failed,
  title,
  level,
  serving,
  narrow,
  onLevel,
  onRange,
}: {
  /** Null while the first read is out. */
  data: LogHistogram | null
  loading: boolean
  /** The read failed: its words stand where the bars would. */
  failed?: ReactNode
  /** "Last 7 days", or the window picked. */
  title: string
  level: Level
  serving: { number: number; since: string } | null
  narrow: boolean
  onLevel: (l: Level) => void
  onRange: (since: string, until: string) => void
}) {
  const b = data?.buckets ?? []
  const count = b.length
  const step = (data?.step_seconds ?? 0) * 1000
  const kinds = kindsOf(level)
  const sumOf = (x: LogHistogram['buckets'][number]) => kinds.reduce((n, k) => n + (x[k] ?? 0), 0)
  const top = Math.max(1, ...b.map(sumOf))
  const errors = sum(b, 'error')
  const warns = sum(b, 'warn')
  const infos = sum(b, 'info') + sum(b, 'debug')

  const plot = useRef<HTMLDivElement>(null)
  const cols = useRef<(HTMLButtonElement | null)[]>([])
  const drag = useRef<{ anchor: number; moved: boolean } | null>(null)
  const [hover, setHover] = useState<number | null>(null)
  const [cur, setCur] = useState(0)
  const [sel, setSel] = useState<{ a: number; b: number } | null>(null)
  // The bars are other ones when the window or the filter changes: what pointed at the old ones lets go.
  const gen = `${b[0]?.start}|${count}|${step}`
  const [seen, setSeen] = useState(gen)
  if (seen !== gen) {
    setSeen(gen)
    setSel(null)
    setHover(null)
    setCur(0)
    drag.current = null
  }
  useEffect(() => {
    const onEscape = (e: globalThis.KeyboardEvent) => {
      if (e.key !== 'Escape') return
      drag.current = null
      setSel(null)
    }
    document.addEventListener('keydown', onEscape)
    return () => document.removeEventListener('keydown', onEscape)
  }, [])

  const at = (clientX: number) => {
    const box = plot.current?.getBoundingClientRect()
    return barAt(clientX, box?.left ?? 0, box?.width ?? 0, count)
  }
  const apply = (a: number, z: number) => {
    const w = barsWindow(
      b.map((x) => x.start),
      step,
      a,
      z,
      Date.now(),
    )
    if (w) onRange(w.since, w.until)
  }
  const down = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || !count) return
    drag.current = { anchor: at(e.clientX), moved: false }
    setSel(null)
    e.currentTarget.setPointerCapture?.(e.pointerId)
  }
  const move = (e: PointerEvent<HTMLDivElement>) => {
    const i = at(e.clientX)
    const d = drag.current
    if (!d) return setHover(i)
    if (i !== d.anchor) d.moved = true
    if (d.moved) setSel({ a: d.anchor, b: i })
  }
  const up = (e: PointerEvent<HTMLDivElement>) => {
    const d = drag.current
    drag.current = null
    setSel(null)
    if (d) apply(d.anchor, at(e.clientX))
  }
  const key = (e: KeyboardEvent<HTMLButtonElement>, i: number) => {
    const to = { ArrowLeft: i - 1, ArrowRight: i + 1, Home: 0, End: count - 1 }[e.key]
    if (to === undefined) return
    e.preventDefault()
    const j = Math.max(0, Math.min(count - 1, to))
    setSel(e.shiftKey ? { a: sel?.a ?? i, b: j } : null)
    setCur(j)
    cols.current[j]?.focus()
  }

  const lo = sel ? Math.min(sel.a, sel.b) : 0
  const hi = sel ? Math.max(sel.a, sel.b) : 0
  const tipFor = (i: number) => {
    const x = b[i]
    const end = new Date(Date.parse(x.start) + step).toISOString()
    const parts = [x.error ? plural(x.error, 'error') : null, x.warn ? plural(x.warn, 'warning') : null].filter(Boolean)
    if (kinds.includes('info') && x.info) parts.push(`${x.info} info`)
    return { head: `${dayOf(x.start)} ${brief(x.start)}–${brief(end)}`, body: parts.join(' · ') || 'no lines' }
  }

  const from = count ? Date.parse(b[0].start) : 0
  const span = count * step
  const pct = (t: number) => ((t - from) / span) * 100
  const marker =
    serving && count && Date.parse(serving.since) > from && Date.parse(serving.since) < from + span
      ? pct(Date.parse(serving.since))
      : null
  // The last label is "now": a tick that close to it would run into it.
  const marks = count ? axisTicks(from, from + span, narrow ? 3 : 7).filter((t) => pct(t.at) < 84) : []

  let body: ReactNode
  if (failed) {
    body = failed
  } else if (!data) {
    body = <Skeleton className="iii-cloud-hist-skeleton" />
  } else if (!count || b.every((x) => !sumOf(x))) {
    body = <p className="iii-cloud-hist-none">No lines in this window.</p>
  } else {
    const shown = hover === null ? null : tipFor(hover)
    body = (
      <>
        {/* biome-ignore lint/a11y/useSemanticElements: <fieldset> would add its own border, padding and min-width */}
        <div
          className="iii-cloud-hist-bars"
          ref={plot}
          role="group"
          aria-label={`Lines per ${stepWords(data.step_seconds)}`}
          onPointerDown={down}
          onPointerMove={move}
          onPointerUp={up}
          onPointerCancel={() => {
            drag.current = null
            setSel(null)
          }}
          onPointerLeave={() => setHover(null)}
        >
          {b.map((x, i) => {
            const n = sumOf(x)
            const tip = tipFor(i)
            return (
              <button
                key={x.start}
                type="button"
                className="iii-cloud-hist-bar"
                data-on={hover === i || undefined}
                tabIndex={i === cur ? 0 : -1}
                aria-label={`${tip.head}: ${tip.body}`}
                ref={(el) => {
                  cols.current[i] = el
                }}
                onFocus={() => {
                  setCur(i)
                  setHover(i)
                }}
                onBlur={() => setHover(null)}
                onKeyDown={(e) => key(e, i)}
                // A mouse and a touch are the pointer's (a drag or a tap); this is a key, or a click with no pointer.
                onClick={(e) => {
                  if (e.detail > 0) return
                  apply(sel?.a ?? i, sel?.b ?? i)
                  setSel(null)
                }}
              >
                {n ? (
                  <span className="iii-cloud-hist-col" style={{ height: `${Math.max(4, (n / top) * 100)}%` }}>
                    {kinds.includes('error') && x.error ? (
                      <span className="iii-cloud-hist-seg" data-level="error" style={{ flexGrow: x.error }} />
                    ) : null}
                    {kinds.includes('warn') && x.warn ? (
                      <span className="iii-cloud-hist-seg" data-level="warn" style={{ flexGrow: x.warn }} />
                    ) : null}
                    {x.info + (x.debug ?? 0) && kinds.includes('info') ? (
                      <span
                        className="iii-cloud-hist-seg"
                        data-level="info"
                        style={{ flexGrow: x.info + (x.debug ?? 0) }}
                      />
                    ) : null}
                  </span>
                ) : (
                  <span className="iii-cloud-hist-zero" />
                )}
              </button>
            )
          })}
          {sel ? (
            <span
              className="iii-cloud-hist-span"
              aria-hidden
              style={{ left: `${(lo / count) * 100}%`, width: `${((hi - lo + 1) / count) * 100}%` }}
            >
              {rangeWords(b[lo].start, new Date(Math.min(Date.parse(b[hi].start) + step, Date.now())).toISOString())}
            </span>
          ) : null}
          {marker !== null && serving ? (
            <span
              className="iii-cloud-hist-mark"
              data-flip={marker > 75 ? '' : undefined}
              style={{ left: `${marker}%` }}
            >
              <span>{`#${serving.number} live · ${brief(serving.since)}`}</span>
            </span>
          ) : null}
          {shown && !sel && !narrow && hover !== null ? (
            <span
              className="iii-cloud-hist-tip"
              role="tooltip"
              style={{ left: `${Math.min(((hover + 1) / count) * 100, 80)}%` }}
            >
              <b>{shown.head}</b>
              <br />
              {shown.body}
            </span>
          ) : null}
        </div>
        <div className="iii-cloud-hist-axis" aria-hidden>
          {marks.map((t) => (
            <span key={t.at} style={{ left: `${pct(t.at)}%` }}>
              {t.label}
            </span>
          ))}
          <span style={{ right: 0 }}>
            {narrow ? 'now' : `now · ${stamp(new Date().toISOString()).replace(/:\d\d$/, '')}`}
          </span>
        </div>
        <p className="iii-cloud-hist-help">
          {narrow
            ? `Tap a bar to read its ${stepWords(data.step_seconds)}.`
            : `Drag across the bars to read that window; a bar alone reads its ${stepWords(data.step_seconds)}.`}
        </p>
      </>
    )
  }

  return (
    <Panel
      className="iii-cloud-panel iii-cloud-hist"
      aria-label="Lines per bucket"
      role="region"
      aria-busy={loading || undefined}
    >
      <PanelHeader className="iii-cloud-panel-head iii-cloud-hist-head">
        <h2>{title}</h2>
        {data && count && !failed ? (
          <span className="iii-cloud-desc">{`every ${stepWords(data.step_seconds)}`}</span>
        ) : null}
        <span className="iii-cloud-grow" />
        {data && count && !failed ? (
          <span className="iii-cloud-hist-legend">
            {kinds.includes('error') ? (
              <span data-level="error">
                {errors && level !== 'error' ? (
                  <button type="button" className="iii-cloud-linkbtn" onClick={() => onLevel('error')}>
                    {plural(errors, 'error')}
                  </button>
                ) : (
                  <span>{errors ? plural(errors, 'error') : 'no errors'}</span>
                )}
              </span>
            ) : null}
            {kinds.includes('warn') ? <span data-level="warn">{plural(warns, 'warning')}</span> : null}
            {kinds.includes('info') ? <span data-level="info">{plural(infos, 'info line')}</span> : null}
          </span>
        ) : null}
      </PanelHeader>
      <div className="iii-cloud-hist-body">{body}</div>
    </Panel>
  )
}
