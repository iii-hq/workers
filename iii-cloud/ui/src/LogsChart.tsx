import { Skeleton } from '@iii-dev/console-ui'
import { type KeyboardEvent, type PointerEvent, type ReactNode, useRef, useState } from 'react'
import * as cl from './cloud'
import { axisTicks, barAt, barsWindow, brief, dayOf, rangeWords, stepWords } from './loglines'
import { plural } from './model'
import { LOG_LEVELS, type LogsFilter } from './route'
import type { LogHistogram } from './types'

type Level = LogsFilter['level']
const KINDS = ['error', 'warn', 'info', 'debug'] as const

/** The levels a filter lets through: the chart counts only those. */
export const kindsOf = (level: Level) =>
  KINDS.filter((k) => LOG_LEVELS.indexOf(k) >= LOG_LEVELS.indexOf(level ?? 'debug'))

/**
 * The lines of the page's filters over time: a neutral bar per bucket, red only for the error share of a bucket. The
 * time is picked on the bars themselves: a drag across them reads that window, a bar alone reads its own span (a
 * touch or a key does the same; Shift and the arrows span). The page reads the new window when `onRange` says it.
 */
export function LogsChart({
  data,
  loading,
  failed,
  level,
  narrow,
  onRange,
}: {
  /** Null while the first read is out. */
  data: LogHistogram | null
  loading: boolean
  /** The read failed: its words stand where the bars would. */
  failed?: ReactNode
  level: Level
  narrow: boolean
  onRange: (since: string, until: string) => void
}) {
  const b = data?.buckets ?? []
  const count = b.length
  const step = (data?.step_seconds ?? 0) * 1000
  const kinds = kindsOf(level)
  const sumOf = (x: LogHistogram['buckets'][number]) => kinds.reduce((n, k) => n + (x[k] ?? 0), 0)
  const top = Math.max(1, ...b.map(sumOf))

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
  // A label that close to the end would run out of the card.
  const marks = count ? axisTicks(from, from + span, narrow ? 3 : 7).filter((t) => pct(t.at) < 94) : []

  let body: ReactNode
  if (failed) {
    body = failed
  } else if (!data) {
    body = <Skeleton className="iii-cloud-hist-skeleton" />
  } else if (!count || b.every((x) => !sumOf(x))) {
    body = <p className="iii-cloud-hist-none">No lines in this window.</p>
  } else {
    const shown = hover === null ? null : tipFor(hover)
    const per = stepWords(data.step_seconds) === 'hour' ? '1 hour' : stepWords(data.step_seconds)
    body = (
      <>
        {/* biome-ignore lint/a11y/useSemanticElements: <fieldset> would add its own border, padding and min-width */}
        <div
          className="iii-cloud-hist-bars"
          ref={plot}
          role="group"
          aria-label={`Lines per ${stepWords(data.step_seconds)}`}
          onKeyDown={(e) => {
            if (e.key !== 'Escape') return
            drag.current = null
            setSel(null)
          }}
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
                      <span className="iii-cloud-hist-err" style={{ height: `${(x.error / n) * 100}%` }} />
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
        </div>
        <p className="iii-cloud-hist-help">
          {narrow
            ? `Each bar is ${per}. Tap one to read it.`
            : `Each bar is ${per}, the red part is its errors. Drag across the bars to read that window.`}
        </p>
      </>
    )
  }

  return (
    <cl.Panel className="iii-cloud-hist" aria-label="Lines per bucket" role="region">
      <div className="iii-cloud-hist-body" aria-busy={loading || undefined}>
        {body}
      </div>
    </cl.Panel>
  )
}
