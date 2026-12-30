/**
 * The plot of a series: the plain `Chart` (typed props, no host) and the pieces a Stat's chart shares with it (the
 * shapes, the readout, the scrub, the measured box). `data.tsx` draws the Chart node with the same pieces.
 */

import {
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
  type PointerEvent as ReactPointerEvent,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import type { Json } from '../host/catalog'
import { markTone, seriesHue, type ToneName, toneColor } from './colors'
import {
  areaOpacity,
  barPath,
  type ChartData,
  chartData,
  chartRange,
  clamp,
  describe,
  empty,
  fmt,
  nearest,
  placeXLabels,
  runs,
  splitPath,
  type Threshold,
  xAt,
} from './data-pure'

// ── What every part takes ────────────────────────────────────────────────────

/** The attributes of a part's outer element. */
export interface PartProps {
  className?: string
  style?: CSSProperties
  'aria-label'?: string
  'data-nui-id'?: number
  'data-testid'?: string
}

/** Those attributes under the part's own class. */
export function rootProps(base: string, props: PartProps) {
  return {
    className: props.className ? `${base} ${props.className}` : base,
    style: props.style,
    'data-nui-id': props['data-nui-id'],
    'data-testid': props['data-testid'],
    'aria-label': props['aria-label'],
  }
}

// ── Shared plumbing ──────────────────────────────────────────────────────────

export interface Box {
  w: number
  h: number
}

/** An element's size, kept current by a ResizeObserver; `fallback` where nothing measures (0 × 0, as under jsdom). */
export function useBox(fallback: Box): [(el: HTMLElement | null) => void, Box] {
  const [el, setEl] = useState<HTMLElement | null>(null)
  const [box, setBox] = useState<Box | null>(null)
  useLayoutEffect(() => {
    if (!el) return
    const measure = () => {
      const r = el.getBoundingClientRect()
      const w = r.width || el.clientWidth
      const h = r.height || el.clientHeight
      setBox((prev) => (prev && prev.w === w && prev.h === h ? prev : { w, h }))
    }
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(el)
    return () => observer.disconnect()
  }, [el])
  return [setEl, { w: box?.w || fallback.w, h: box?.h || fallback.h }]
}

/** An id usable in `url(#…)`. */
export function useSvgId(prefix: string): string {
  return `nui-${prefix}-${useId().replace(/[^a-zA-Z0-9_-]/g, '')}`
}

/** The width of one character of the axis labels (Geist Mono 11). */
export const MICRO_CHAR = 6.7

/** A Micro label's width in px, estimated (the UI mono face: about 0.6 em a character at 11 px). */
export function microWidth(text: string): number {
  return text.length * MICRO_CHAR
}

export type PointerHandlers = {
  onPointerDown?: (e: ReactPointerEvent<HTMLElement>) => void
  onPointerMove?: (e: ReactPointerEvent<HTMLElement>) => void
  onPointerUp?: (e: ReactPointerEvent<HTMLElement>) => void
  onPointerLeave?: (e: ReactPointerEvent<HTMLElement>) => void
  onPointerCancel?: (e: ReactPointerEvent<HTMLElement>) => void
}

/** The x of a pointer event inside its element (the element's own left edge is 0). */
export function localX(e: ReactPointerEvent<HTMLElement>): number {
  return e.clientX - e.currentTarget.getBoundingClientRect().left
}

export function capture(e: ReactPointerEvent<HTMLElement>): void {
  try {
    e.currentTarget.setPointerCapture?.(e.pointerId)
  } catch {
    // A synthetic or already released pointer: nothing to capture.
  }
}

/**
 * A scrub over a plot: the point under the pointer while it is pressed (and under a hovering mouse), `onRelease` with
 * the point when the press ends. `locate` turns an x inside the element into a point index.
 */
export function useScrub(
  enabled: boolean,
  locate: (x: number) => number,
  onRelease: ((index: number) => void) | null,
): { index: number | null; set: (i: number | null) => void; handlers: PointerHandlers } {
  const [index, setIndex] = useState<number | null>(null)
  const pressed = useRef(false)
  if (!enabled) return { index: null, set: setIndex, handlers: {} }
  return {
    index,
    set: setIndex,
    handlers: {
      onPointerDown: (e) => {
        if (e.button > 0) return
        pressed.current = true
        capture(e)
        setIndex(locate(localX(e)))
      },
      onPointerMove: (e) => {
        if (pressed.current || e.pointerType === 'mouse') setIndex(locate(localX(e)))
      },
      onPointerUp: (e) => {
        if (!pressed.current) return
        pressed.current = false
        const i = locate(localX(e))
        if (e.pointerType === 'mouse') setIndex(i)
        else setIndex(null)
        onRelease?.(i)
      },
      onPointerLeave: () => {
        if (!pressed.current) setIndex(null)
      },
      onPointerCancel: () => {
        pressed.current = false
        setIndex(null)
      },
    },
  }
}

/** A plot's rectangle inside its SVG. */
export interface Plot {
  left: number
  top: number
  width: number
  height: number
}

/** A series' highest value (`floor` when it has none). */
function topOf(values: (number | null)[], floor: number): number {
  return values.reduce<number>((m, v) => (v === null ? m : Math.max(m, v)), floor)
}

/**
 * The series of a Chart or a Stat as SVG: bars, or lines (smooth or straight) with, for an area, their fills under
 * every line, each a vertical gradient of its hue from the series' highest point to nothing at the plot's bottom (or
 * at `fillTo`, where the fills end: a backdrop's bottom edge). Gaps (null) break a line; a lone point is a dot.
 * `tones[s][i]` is a bar's tone instead of its series' colour.
 */
export function SeriesShapes({
  data,
  kind,
  lo,
  hi,
  colors,
  plot,
  gradient,
  smooth,
  fillTo,
  tones,
  ahead,
  toned,
  highlight = 0,
  zeros,
}: {
  data: ChartData
  kind: string
  lo: number
  hi: number
  colors: string[]
  plot: Plot
  gradient: string
  smooth: boolean
  fillTo?: number
  tones?: (ToneName | null)[][] | null
  /** Lines and areas: how many of the points have been; the ones from there on are the way ahead, in dashes. */
  ahead?: number
  /** The series drawn in a tone, to compare the others with: no fill, a thinner way ahead. */
  toned?: boolean[]
  /** Bars: those before it are at 45 %. */
  highlight?: number
  /** Bars: a point of 0 has a tick, and a small one isn't smaller than it. */
  zeros?: boolean
}): ReactNode {
  if (empty(data)) return null
  const n = data.points
  const bars = kind === 'bar'
  const y = (v: number) => plot.top + plot.height - ((clamp(v, lo, hi) - lo) / (hi - lo)) * plot.height
  const base = y(clamp(0, lo, hi))
  if (bars) {
    const slot = plot.width / n
    const w = (slot * 0.7) / data.series.length
    // Side by side, 1 px between two.
    const wide = data.series.length > 1 ? Math.max(w - 1, Math.min(w, 1)) : w
    return data.series.map((values, s) => (
      // biome-ignore lint/suspicious/noArrayIndexKey: series are positional
      <g key={s} className="nui-chart-series" data-series={s} style={{ fill: colors[s] }}>
        {values.map((v, i) => {
          if (v === null) return null
          const left = plot.left + (i + 0.5) * slot - slot * 0.35 + s * w
          const tick = zeros && v === 0
          const least = !zeros ? 0 : tick ? 2 : 3
          const up = v >= 0
          const top = up ? Math.min(y(v), base - least) : base
          const bottom = up ? base : Math.max(y(v), base + least)
          if (bottom - top < 0.5) return null
          const tone = tones?.[s]?.[i]
          return (
            <path
              // biome-ignore lint/suspicious/noArrayIndexKey: a bar is its point's index
              key={i}
              className="nui-chart-bar"
              data-index={i}
              data-tone={tone ?? undefined}
              style={{
                fill: tick ? 'var(--nui-faint)' : tone ? toneColor(tone) : undefined,
                opacity: i < highlight ? 0.45 : undefined,
              }}
              d={barPath(left, top, wide, bottom - top)}
            />
          )
        })}
      </g>
    ))
  }
  const round = (v: number) => Number(v.toFixed(2))
  const floor = fillTo ?? base
  const fade = Math.max(floor, plot.top + plot.height)
  const opacity = areaOpacity(data.series.length)
  // Each run between gaps: its points' x and y, and its path.
  // Each series (its gradient's id) and its runs between gaps: their points' x and y, and their paths.
  const shapes = data.series.map((values, s) => ({
    s,
    id: `${gradient}-${s}`,
    color: colors[s],
    top: y(topOf(values, lo)),
    runs: runs(values).map(([from, to]) => {
      const X: number[] = []
      const Y: number[] = []
      for (let k = from; k <= to; k++) {
        X.push(plot.left + xAt(k, n, plot.width, false))
        Y.push(y(values[k] as number))
      }
      // One curve through both, cut at the last point that was.
      const been = ahead === undefined ? X.length : Math.min(X.length, Math.max(0, ahead - from))
      const { line, rest } = splitPath(X, Y, smooth, been)
      return { key: `${s}-${from}`, X: X.slice(0, been), Y: Y.slice(0, been), line, rest }
    }),
  }))
  return (
    <>
      {kind === 'area' ? (
        <>
          <defs>
            {shapes.map((sh) => (
              <linearGradient
                key={sh.id}
                id={sh.id}
                gradientUnits="userSpaceOnUse"
                x1="0"
                y1={round(Math.min(sh.top, fade - 1))}
                x2="0"
                y2={round(fade)}
              >
                <stop offset="0" style={{ stopColor: sh.color, stopOpacity: opacity }} />
                <stop offset="1" style={{ stopColor: sh.color, stopOpacity: 0 }} />
              </linearGradient>
            ))}
          </defs>
          <g className="nui-chart-fills">
            {shapes.map((sh) =>
              sh.runs.map((r) =>
                r.X.length < 2 || toned?.[sh.s] ? null : (
                  <path
                    key={r.key}
                    className="nui-chart-fill"
                    data-series={sh.s}
                    d={`${r.line}L${round(r.X[r.X.length - 1])} ${round(floor)}L${round(r.X[0])} ${round(floor)}Z`}
                    style={{ fill: `url(#${sh.id})` }}
                  />
                ),
              ),
            )}
          </g>
        </>
      ) : null}
      {shapes.map((sh) => (
        <g key={sh.id} className="nui-chart-series" data-series={sh.s}>
          {sh.runs.map((r) =>
            r.rest ? (
              <g key={r.key}>
                {r.line ? <path className="nui-chart-line" d={r.line} style={{ stroke: sh.color }} /> : null}
                <path
                  className="nui-chart-line nui-chart-ahead"
                  data-toned={toned?.[sh.s] || undefined}
                  d={r.rest}
                  style={{ stroke: sh.color }}
                />
              </g>
            ) : r.X.length === 0 ? null : r.X.length < 2 ? (
              <circle
                key={r.key}
                className="nui-chart-point"
                cx={round(r.X[0])}
                cy={round(r.Y[0])}
                r={2}
                style={{ fill: sh.color }}
              />
            ) : (
              <path key={r.key} className="nui-chart-line" d={r.line} style={{ stroke: sh.color }} />
            ),
          )}
        </g>
      ))}
    </>
  )
}

/** The readout's marks in the plot: a rule at the point and a dot on each series. */
export function ReadoutMarks({
  data,
  index,
  kind,
  lo,
  hi,
  colors,
  plot,
}: {
  data: ChartData
  index: number
  kind: string
  lo: number
  hi: number
  colors: string[]
  plot: Plot
}): ReactNode {
  const n = data.points
  const bars = kind === 'bar'
  const cx = plot.left + xAt(index, n, plot.width, bars)
  const y = (v: number) => plot.top + plot.height - ((clamp(v, lo, hi) - lo) / (hi - lo)) * plot.height
  const slot = plot.width / n
  return (
    <g className="nui-chart-readout">
      <line className="nui-chart-rule" x1={cx} x2={cx} y1={plot.top} y2={plot.top + plot.height} />
      {data.series.map((values, s) => {
        const v = values[index]
        if (v === null || v === undefined) return null
        const x = bars
          ? plot.left + (index + 0.5) * slot - slot * 0.35 + ((s + 0.5) * slot * 0.7) / data.series.length
          : cx
        return (
          // biome-ignore lint/suspicious/noArrayIndexKey: series are positional
          <circle key={s} className="nui-chart-dot" cx={x} cy={y(v)} r={3} style={{ fill: colors[s] }} />
        )
      })}
    </g>
  )
}

/** A value with its unit after a space. */
export function withUnit(unit: string | null): (value: number) => string {
  return (v) => (unit ? `${fmt(v)} ${unit}` : fmt(v))
}

/** The readout's bubble: the point's label, then each series' value (with its name). */
export function Bubble({
  data,
  index,
  x,
  top,
  width,
  title,
  names,
  format,
  colors,
}: {
  data: ChartData
  index: number
  x: number
  top: number
  width: number
  title: string | null
  names: readonly string[] | null
  format: (value: number) => string
  colors: string[]
}): ReactNode {
  const style: CSSProperties = { top }
  // Beside the rule, on the side with more room.
  if (x > width / 2) style.right = Math.max(0, width - x + 8)
  else style.left = x + 8
  return (
    <div className="nui-chart-bubble" style={style} aria-hidden="true">
      {title ? <div className="nui-t-smallStrong nui-chart-bubble-title">{title}</div> : null}
      {data.series.map((values, s) => {
        const v = values[index]
        const name = names?.[s]?.trim() ? names[s] : null
        return (
          // biome-ignore lint/suspicious/noArrayIndexKey: series are positional
          <div key={s} className="nui-chart-bubble-row nui-t-small">
            <span className="nui-dot6" style={{ background: colors[s] }} />
            {name ? <span className="nui-chart-bubble-name">{name}</span> : null}
            <span className="nui-tnum">{v === null || v === undefined ? '–' : format(v)}</span>
          </div>
        )
      })}
    </div>
  )
}

// ── Chart ────────────────────────────────────────────────────────────────────

/**
 * Bars' tones instead of their series' colour: with one series as `number[]`, one per point; with `number[][]`, one
 * entry per series, a tone for all its bars or an array with one per point.
 */
export type ChartTones = readonly (ToneName | null | readonly (ToneName | null)[])[]

/** A dashed line across the plot; `tone` defaults to muted. */
export type ChartThreshold = Partial<Threshold> & { value: number }

export interface ChartProps extends PartProps {
  /** One series, or one per line; null is a gap. */
  series: readonly (number | null)[] | readonly (readonly (number | null)[])[]
  /** Default line. */
  kind?: 'line' | 'area' | 'bar'
  /** A CSS colour per series; a missing one takes the series hues in turn. */
  colors?: readonly (string | null | undefined)[]
  /** Bars only. */
  tones?: ChartTones | null
  /** The x labels, one per point. */
  labels?: readonly string[] | null
  /** The whole chart's height in px, or `fill` when the layout sizes it. Without it the plot is 120 px tall. */
  height?: number | 'fill'
  min?: number | null
  max?: number | null
  /** The y range's labels and the x labels. */
  axes?: boolean
  unit?: string | null
  /** Series names: a row under the chart, and the readout's names. */
  legend?: readonly string[] | null
  thresholds?: readonly ChartThreshold[]
  /** Default true: lines and areas through a monotone curve. */
  smooth?: boolean
  /** A value in the readout and in the description; by default the number and `unit`. */
  format?: (value: number) => string
  /** A point was picked (a tap, a drag's release, Enter). Without it the readout only shows. */
  onSelect?: (index: number) => void
}

/** The tones a screen reader says. */
const SPOKEN: readonly (ToneName | null)[] = ['success', 'warning', 'danger']

/** What a chart's description ends with: each bar whose tone says something, with its label and value. */
export function spokenTones(
  data: ChartData,
  tones: (ToneName | null)[][] | null,
  valueText: (value: number) => string,
  labels?: readonly string[] | null,
  legend?: readonly string[] | null,
): string {
  const spoken: string[] = []
  if (tones) {
    for (let i = 0; i < data.points; i++) {
      data.series.forEach((values, s) => {
        const v = values[i]
        const tone = tones[s][i]
        if (v === null || !SPOKEN.includes(tone)) return
        const name = data.series.length > 1 ? legend?.[s] : null
        spoken.push([labels?.[i], name, valueText(v), tone].filter(Boolean).join(' '))
      })
    }
  }
  return spoken.length ? `; ${spoken.join(', ')}` : ''
}

export function Chart(props: ChartProps): ReactNode {
  const {
    series,
    kind = 'line',
    tones: givenTones,
    labels,
    height,
    min = null,
    max = null,
    axes = false,
    unit = null,
    legend,
    thresholds: marks = [],
    smooth = true,
    format,
    onSelect,
  } = props
  const data = useMemo(
    () => chartData(series as unknown as Json, Number.POSITIVE_INFINITY, Number.POSITIVE_INFINITY),
    [series],
  )
  const bars = kind === 'bar'
  const color = (s: number) => props.colors?.[s] ?? seriesHue(null, s)
  const colors = data.series.map((_, s) => color(s))
  const flat = !series.some((e) => Array.isArray(e))
  const tones =
    bars && givenTones
      ? data.series.map((values, s) => {
          const entry = flat ? givenTones : givenTones[s]
          return values.map((_, i) => markTone(Array.isArray(entry) ? entry[i] : entry))
        })
      : null
  /** Each series' colour at a point: its bar's tone where it has one. */
  const colorsAt = (i: number) =>
    colors.map((c, s) => {
      const tone = tones?.[s]?.[i]
      return tone ? toneColor(tone) : c
    })
  /** A series' legend dot: the tone when all its bars have that one, else its colour. */
  const legendColor = (s: number) => {
    const drawn = new Set(data.series[s]?.flatMap((v, i) => (v === null ? [] : [tones?.[s]?.[i] ?? null])))
    const [tone] = drawn
    return drawn.size === 1 && tone ? toneColor(tone) : color(s)
  }
  const [lo, hi] = chartRange(data, bars, min, max)
  const select = !!onSelect
  const gradient = useSvgId('chart')
  const sized = height !== undefined
  const [ref, box] = useBox({ w: 320, h: 120 })
  const w = box.w
  const h = sized ? box.h : 120

  // The plot inside the box: with axes, the y labels' column at the start and the x labels' row under it.
  let plot: Plot = { left: 0, top: 4, width: w, height: Math.max(1, h - 6) }
  const axisText = withUnit(unit)
  const hiText = axisText(hi)
  const loText = axisText(lo)
  const hasX = axes && !!labels?.length
  if (axes) {
    const yw = Math.max(microWidth(hiText), microWidth(loText)) + 6
    const xh = hasX ? 18 : 0
    const top = 4 + 7
    plot = { left: yw, top, width: Math.max(1, w - yw), height: Math.max(1, h - xh - 7 - top) }
  }
  const y = (v: number) => plot.top + plot.height - ((v - lo) / (hi - lo)) * plot.height

  const scrub = useScrub(!empty(data), (x) => nearest(x - plot.left, data.points, plot.width, bars), onSelect ?? null)
  const index = scrub.index !== null && scrub.index < data.points ? scrub.index : null
  const onKeyDown = (e: ReactKeyboardEvent<HTMLElement>) => {
    const n = data.points
    if (!n) return
    let next: number | null = null
    if (e.key === 'ArrowRight') next = index === null ? 0 : Math.min(n - 1, index + 1)
    else if (e.key === 'ArrowLeft') next = index === null ? n - 1 : Math.max(0, index - 1)
    else if (e.key === 'Home') next = 0
    else if (e.key === 'End') next = n - 1
    else if ((e.key === 'Enter' || e.key === ' ') && index !== null) {
      e.preventDefault()
      onSelect?.(index)
      return
    } else if (e.key === 'Escape') {
      scrub.set(null)
      return
    }
    if (next !== null) {
      e.preventDefault()
      scrub.set(next)
    }
  }

  const valueText = format ?? axisText
  const description = describe(data, unit, 'Chart', format) + spokenTones(data, tones, valueText, labels, legend)

  const root = rootProps('nui-chart', props)
  return (
    <div {...root} style={typeof height === 'number' ? { height, ...root.style } : root.style}>
      <div
        ref={ref}
        className="nui-chart-plot"
        style={sized ? { flex: '1 1 auto', minHeight: 0 } : { height: 120 }}
        role="img"
        aria-label={description}
        data-kind={kind}
        data-select={select || undefined}
        tabIndex={select && !empty(data) ? 0 : undefined}
        onKeyDown={select ? onKeyDown : undefined}
        onBlur={select ? () => scrub.set(null) : undefined}
        {...scrub.handlers}
      >
        <svg width={w} height={h} aria-hidden="true" focusable="false">
          {axes ? (
            <g className="nui-chart-axes">
              <line
                className="nui-chart-hairline"
                x1={plot.left}
                x2={plot.left + plot.width}
                y1={plot.top}
                y2={plot.top}
              />
              <line
                className="nui-chart-hairline"
                x1={plot.left}
                x2={plot.left + plot.width}
                y1={plot.top + plot.height}
                y2={plot.top + plot.height}
              />
              <text className="nui-chart-text nui-chart-y" x={0} y={plot.top} dominantBaseline="middle">
                {hiText}
              </text>
              <text className="nui-chart-text nui-chart-y" x={0} y={plot.top + plot.height} dominantBaseline="middle">
                {loText}
              </text>
              {hasX
                ? placeXLabels(labels, data.points, plot.left, plot.width, w, bars, MICRO_CHAR).map((l) => (
                    <text
                      key={l.index}
                      className="nui-chart-text nui-chart-x"
                      data-index={l.index}
                      x={l.left}
                      y={h - 3}
                    >
                      {l.text}
                    </text>
                  ))
                : null}
            </g>
          ) : null}
          <SeriesShapes
            data={data}
            kind={kind}
            lo={lo}
            hi={hi}
            colors={colors}
            plot={plot}
            gradient={gradient}
            smooth={smooth}
            tones={tones}
          />
          {marks.map((t, k) => {
            if (t.value < lo || t.value > hi) return null
            const ty = y(t.value)
            const tone = t.tone ?? 'muted'
            const stroke = toneColor(tone)
            return (
              // biome-ignore lint/suspicious/noArrayIndexKey: thresholds are positional
              <g key={k} className="nui-chart-threshold" data-tone={tone}>
                <line x1={plot.left} x2={plot.left + plot.width} y1={ty} y2={ty} style={{ stroke }} />
                {t.label ? (
                  <text
                    className="nui-chart-text"
                    x={plot.left + plot.width}
                    y={ty - 15 >= 0 ? ty - 3 : ty + 12}
                    textAnchor="end"
                    style={{ fill: stroke }}
                  >
                    {t.label}
                  </text>
                ) : null}
              </g>
            )
          })}
          {index !== null ? (
            <ReadoutMarks data={data} index={index} kind={kind} lo={lo} hi={hi} colors={colorsAt(index)} plot={plot} />
          ) : null}
        </svg>
        {index !== null ? (
          <Bubble
            data={data}
            index={index}
            x={plot.left + xAt(index, data.points, plot.width, bars)}
            top={plot.top}
            width={w}
            title={labels?.[index] ?? null}
            names={legend ?? null}
            format={valueText}
            colors={colorsAt(index)}
          />
        ) : null}
      </div>
      {legend?.length ? (
        <div className="nui-data-legend nui-chart-legend">
          {legend.map((name, s) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: legend entries are positional
            <span key={s} className="nui-data-legend-item nui-t-small">
              <span className="nui-dot8" style={{ background: legendColor(s) }} />
              <span>{name}</span>
            </span>
          ))}
        </div>
      ) : null}
    </div>
  )
}
