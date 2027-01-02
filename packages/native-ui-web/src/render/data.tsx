/**
 * Catalogue 3's data types (projects/native-ui-catalog-3 design.md): Stat, Chart, Gauge, Meter, Steps and
 * Waveform, drawn whole by the host (no node per point) as SVG and a little HTML. Plots size themselves from their
 * box (ResizeObserver; 320 px wide where nothing measures, as under jsdom). A press or a drag over a Chart or a Stat's
 * chart shows the readout and sends `select [index]` on release; a Waveform sends `select [fraction]`; a tap on a
 * step sends `select [index]`. Catalogue 4's chart style: lines smooth unless a Chart says `curve: straight`, areas
 * with a fading gradient, and a Stat's series as its backdrop (`chart: backdrop`).
 */

import { type PartState, stateOf } from '@iii-dev/native-ui/parts'
import {
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
  type PointerEvent as ReactPointerEvent,
  useContext,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import type { Json } from '../host/catalog'
import { HOST_CATALOG } from '../host/host'
import {
  common,
  hueColor,
  Icon,
  ItemContext,
  type Props,
  seriesHue,
  subscribed,
  toneColor,
  useFire,
  useHost,
  usePress,
} from './core'
import {
  arcPath,
  areaOpacity,
  BACKDROP_MIN,
  barCorner,
  barPath,
  type ChartData,
  chartData,
  chartRange,
  clamp,
  describe,
  doneLink,
  empty,
  fmt,
  focusStep,
  gaugeLevel,
  gaugeThresholds,
  limit,
  meterParts,
  meterValues,
  nearest,
  opposedStacks,
  percent,
  placeXLabels,
  quietStep,
  resample,
  runs,
  type Step,
  type StepState,
  sparkRange,
  splitPath,
  stepItems,
  stepStateName,
  thresholds,
  valueAt,
  WAVE_BAR,
  WAVE_GAP,
  waveBars,
  waveMarkers,
  wavePeaks,
  xAt,
} from './data-math'
import { pointIn } from './files'
import { useTextWidth } from './measure'
import type { NodeComponent, NodeProps } from './node'
import { Diamond, Disc, hueOf, Lines, stateFill, toneOf } from './parts'

// ── Shared plumbing ──────────────────────────────────────────────────────────

/** An optional text prop: null when missing or blank. */
function opt(p: Props, name: string): string | null {
  const s = p.str(name)
  return s?.trim() ? s : null
}

/** Logs, once per app, that a prop was cut at one of catalog.json › limits. */
function useCut(cut: boolean, type: string, what: string, limitName: string, max: number): void {
  const host = useHost()
  useEffect(() => {
    if (cut)
      host.logOnce(
        `limit:${type}:${what}`,
        `${type}: more ${what} than limits.${limitName} (${max}); the host draws ${max}`,
      )
  }, [cut, host, type, what, limitName, max])
}

interface Box {
  w: number
  h: number
}

/**
 * An element's own size, kept current by a ResizeObserver, whatever scale it is drawn at (a preview shown smaller
 * than its window); `fallback` where nothing measures (0 × 0, as under jsdom).
 */
function useBox(fallback: Box): [(el: HTMLElement | null) => void, Box] {
  const [el, setEl] = useState<HTMLElement | null>(null)
  const [box, setBox] = useState<Box | null>(null)
  useLayoutEffect(() => {
    if (!el) return
    const measure = () => {
      const r = el.getBoundingClientRect()
      // The rect has the fractions, and is the scaled one when there is a scale: then the element's own px.
      const own = (seen: number, whole: number) => (whole && Math.abs(seen - whole) >= 1 ? whole : seen || whole)
      const w = own(r.width, el.offsetWidth)
      const h = own(r.height, el.offsetHeight)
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
function useSvgId(prefix: string): string {
  return `nui-${prefix}-${useId().replace(/[^a-zA-Z0-9_-]/g, '')}`
}

/** A Micro label's width in px, estimated (the UI mono face: about 0.6 em a character at 11 px). */
/** The width of one character of the axis labels (Geist Mono 11). */
const MICRO_CHAR = 6.7

function microWidth(text: string): number {
  return text.length * MICRO_CHAR
}

type PointerHandlers = {
  onPointerDown?: (e: ReactPointerEvent<HTMLElement>) => void
  onPointerMove?: (e: ReactPointerEvent<HTMLElement>) => void
  onPointerUp?: (e: ReactPointerEvent<HTMLElement>) => void
  onPointerLeave?: (e: ReactPointerEvent<HTMLElement>) => void
  onPointerCancel?: (e: ReactPointerEvent<HTMLElement>) => void
}

/** The x of a pointer event inside its element (the element's own left edge is 0). */
function localX(e: ReactPointerEvent<HTMLElement>): number {
  return pointIn(e, e.currentTarget).x
}

function capture(e: ReactPointerEvent<HTMLElement>): void {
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
function useScrub(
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
interface Plot {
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
 */
function SeriesShapes({
  data,
  kind,
  lo,
  hi,
  colors,
  plot,
  gradient,
  smooth,
  fillTo,
  ahead,
  toned,
  highlight = 0,
  toneAt,
  zeros,
  stacked,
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
  /** How many of the points have been; the ones from there on are the way ahead: a line in dashes, bars hollow. */
  ahead?: number
  /** The series drawn in a tone, to compare the others with: no fill, a thinner way ahead. */
  toned?: boolean[]
  /** Bars: those before it are at 45 %. */
  highlight?: number
  /** Bars: the colour of a point that has a tone. */
  toneAt?: (series: number, i: number) => string | null
  /** Bars: a point of 0 has a tick, and a small one isn't smaller than it. */
  zeros?: boolean
  /** Bars, opposed: where each one starts (`data` says where it ends). */
  stacked?: ChartData
}): ReactNode {
  if (empty(data)) return null
  const n = data.points
  const bars = kind === 'bar'
  const y = (v: number) => plot.top + plot.height - ((clamp(v, lo, hi) - lo) / (hi - lo)) * plot.height
  const base = y(clamp(0, lo, hi))
  if (bars) {
    const slot = plot.width / n
    const w = (slot * 0.7) / (stacked ? 1 : data.series.length)
    // Side by side, 1 px between two.
    const wide = data.series.length > 1 && !stacked ? Math.max(w - 1, Math.min(w, 1)) : w
    return data.series.map((values, s) => (
      // biome-ignore lint/suspicious/noArrayIndexKey: series are positional
      <g key={s} className="nui-chart-series" data-series={s} style={{ fill: colors[s] }}>
        {values.map((v, i) => {
          if (v === null) return null
          const left = plot.left + (i + 0.5) * slot - slot * 0.35 + (stacked ? 0 : s * w)
          if (stacked) {
            // From where the one before it ended, and 2 px clear of the zero line.
            const from = stacked.series[s][i] ?? 0
            const clear = from === 0 ? 2 : 0
            const top = s === 0 ? y(v) : y(from) + clear
            const bottom = s === 0 ? y(from) - clear : y(v)
            if (bottom - top < 0.5) return null
            const fill = toneAt?.(s, i) ?? undefined
            const opacity = i < highlight ? 0.45 : undefined
            const d = barPath(left, top, wide, bottom - top)
            // biome-ignore lint/suspicious/noArrayIndexKey: a bar is its point's index
            return <path key={i} className="nui-chart-bar" data-index={i} style={{ fill, opacity }} d={d} />
          }
          const tick = zeros && v === 0
          const least = !zeros ? 0 : tick ? 2 : 3
          const up = v >= 0
          const top = up ? Math.min(y(v), base - least) : base
          const bottom = up ? base : Math.max(y(v), base + least)
          if (bottom - top < 0.5) return null
          if (ahead !== undefined && i >= ahead) {
            const thin = wide < 4
            return (
              <path
                // biome-ignore lint/suspicious/noArrayIndexKey: a bar is its point's index
                key={i}
                className="nui-chart-bar nui-chart-bar-ahead"
                data-index={i}
                data-thin={thin || undefined}
                style={thin ? undefined : { stroke: colors[s] }}
                d={
                  thin
                    ? barPath(left, top, wide, bottom - top)
                    : barPath(left + 0.75, top + 0.75, wide - 1.5, Math.max(0.5, bottom - top - 1.5))
                }
              />
            )
          }
          return (
            <path
              // biome-ignore lint/suspicious/noArrayIndexKey: a bar is its point's index
              key={i}
              className="nui-chart-bar"
              data-index={i}
              style={{
                fill: tick ? 'var(--nui-faint)' : (toneAt?.(s, i) ?? undefined),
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
function ReadoutMarks({
  data,
  index,
  kind,
  lo,
  hi,
  colors,
  plot,
  stacked,
}: {
  data: ChartData
  index: number
  kind: string
  lo: number
  hi: number
  colors: string[]
  plot: Plot
  stacked?: boolean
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
        const x =
          bars && !stacked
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

/** The readout's bubble: the point's label, then each series' value (with its name and the unit). */
function Bubble({
  data,
  index,
  x,
  top,
  width,
  title,
  names,
  unit,
  colors,
}: {
  data: ChartData
  index: number
  x: number
  top: number
  width: number
  title: string | null
  names: string[] | null
  unit: string | null
  colors: string[]
}): ReactNode {
  const u = unit ? ` ${unit}` : ''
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
            <span className="nui-tnum">{v === null || v === undefined ? '–' : `${fmt(v)}${u}`}</span>
          </div>
        )
      })}
    </div>
  )
}

// ── Stat ─────────────────────────────────────────────────────────────────────

function Stat({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const press = subscribed(p, 'press')
  const tile = usePress(press ? () => fire(p.node, 'press') : null, null, { role: press ? 'button' : undefined })
  // A scrub on a chart that selects is not also a press of the tile.
  const handlers = tile.onClick
    ? {
        ...tile,
        onClick: (e: ReactMouseEvent) => {
          if ((e.target as Element).closest?.('.nui-stat-spark[data-select], .nui-stat-backdrop[data-select]')) return
          tile.onClick?.(e)
        },
      }
    : tile
  const hue = hueColor(p.en('hue'))
  const icon = opt(p, 'icon')
  const label = opt(p, 'label')
  const unit = opt(p, 'unit')
  const delta = opt(p, 'delta')
  const deltaTone = p.en('deltaTone') ?? 'default'
  const detail = opt(p, 'detail')
  const raw = p.raw('series')
  const max = limit('maxStatPoints', 120)
  const data = useMemo(() => (raw === null ? null : chartData(raw, 1, max)), [raw, max])
  useCut(data?.cutPoints === true, 'Stat', 'points', 'maxStatPoints', max)
  const shown = data && !empty(data) ? data : null
  // The backdrop: the series below the text, edge to edge, down to the bottom edge (never behind the text).
  const backdrop = shown !== null && p.en('chart') === 'backdrop'
  const chart = shown
    ? { p, data: shown, kind: p.en('seriesKind') ?? 'area', color: hue ?? 'var(--nui-hue-blue)', unit }
    : null
  const className = `nui-stat${press ? ' nui-pressable' : ''}${backdrop ? ' nui-stat-backdropped' : ''}`
  return (
    <div {...common(p, parent, className, undefined, backdrop ? { padding: false } : {})} {...handlers}>
      <div className="nui-stat-text">
        {icon || label ? (
          <div className="nui-stat-head">
            {icon ? <Icon name={icon} size={16} color={hue ?? 'var(--nui-muted)'} /> : null}
            {label ? <span className="nui-t-small nui-stat-label">{label}</span> : null}
          </div>
        ) : null}
        <div className="nui-stat-row">
          <span className="nui-t-title nui-tnum nui-stat-value">{p.text('value')}</span>
          {unit ? <span className="nui-t-small nui-stat-unit">{unit}</span> : null}
          {delta ? (
            <span
              className="nui-t-smallStrong nui-stat-delta"
              style={{ color: deltaTone === 'default' ? 'var(--nui-text-secondary)' : toneColor(deltaTone) }}
            >
              {delta}
            </span>
          ) : null}
        </div>
        {detail ? <div className="nui-t-small nui-stat-detail">{detail}</div> : null}
      </div>
      {chart ? backdrop ? <Backdrop {...chart} /> : <Sparkline {...chart} /> : null}
    </div>
  )
}

interface StatChartProps {
  p: Props
  data: ChartData
  kind: string
  color: string
  unit: string | null
}

/** A Stat's series under the text: 32 px, its own range, always smooth, the readout under a pointer. */
function Sparkline({ p, data, kind, color, unit }: StatChartProps): ReactNode {
  const [ref, box] = useBox({ w: 296, h: 32 })
  const bars = kind === 'bar'
  // The line's ends and its round caps inside the tile.
  const pad = bars ? 0 : 2
  const plot: Plot = { left: pad, top: pad, width: Math.max(1, box.w - 2 * pad), height: 32 - 2 * pad }
  return (
    <StatPlot
      className="nui-stat-spark"
      boxRef={ref}
      box={{ w: box.w, h: 32 }}
      plot={plot}
      p={p}
      data={data}
      kind={kind}
      color={color}
      unit={unit}
    />
  )
}

/**
 * A Stat's series as its backdrop: across the whole width, from just below the text to the bottom edge, with what
 * height the text leaves (the CSS gives it 32 px at the Stat's own height); under BACKDROP_MIN it is not drawn.
 */
function Backdrop({ p, data, kind, color, unit }: StatChartProps): ReactNode {
  const [ref, box] = useBox({ w: 296, h: 32 })
  const bars = kind === 'bar'
  // Room for the line's stroke at the top and the bottom; bars and fills reach the bottom edge.
  const plot: Plot = bars
    ? { left: 0, top: 2, width: Math.max(1, box.w), height: Math.max(1, box.h - 2) }
    : { left: 0, top: 2, width: Math.max(1, box.w), height: Math.max(1, box.h - 4) }
  return (
    <StatPlot
      className="nui-stat-backdrop"
      boxRef={ref}
      box={box}
      plot={plot}
      fillTo={box.h}
      hidden={box.h < BACKDROP_MIN}
      p={p}
      data={data}
      kind={kind}
      color={color}
      unit={unit}
    />
  )
}

/** The plot of a Stat's series: the shapes, the readout under a pointer, `select [index]` on release. */
function StatPlot({
  className,
  boxRef,
  box,
  plot,
  fillTo,
  hidden = false,
  p,
  data,
  kind,
  color,
  unit,
}: StatChartProps & {
  className: string
  boxRef: (el: HTMLElement | null) => void
  box: Box
  plot: Plot
  fillTo?: number
  hidden?: boolean
}): ReactNode {
  const fire = useFire()
  const select = subscribed(p, 'select')
  const gradient = useSvgId('spark')
  const bars = kind === 'bar'
  const [lo, hi] = sparkRange(data, bars)
  const scrub = useScrub(
    !hidden,
    (x) => nearest(x - plot.left, data.points, plot.width, bars),
    select ? (i) => fire(p.node, 'select', [i]) : null,
  )
  const colors = [color]
  const index = scrub.index !== null && scrub.index < data.points ? scrub.index : null
  return (
    <div
      ref={boxRef}
      className={className}
      role="img"
      aria-label={describe(data, unit, 'Trend')}
      aria-hidden={hidden || undefined}
      data-select={(select && !hidden) || undefined}
      data-hidden={hidden || undefined}
      {...scrub.handlers}
    >
      {hidden ? null : (
        <>
          <svg width={box.w} height={box.h} aria-hidden="true" focusable="false">
            <SeriesShapes
              data={data}
              kind={kind}
              lo={lo}
              hi={hi}
              colors={colors}
              plot={plot}
              gradient={gradient}
              smooth
              fillTo={fillTo}
            />
            {index !== null ? (
              <ReadoutMarks data={data} index={index} kind={kind} lo={lo} hi={hi} colors={colors} plot={plot} />
            ) : null}
          </svg>
          {index !== null ? (
            <Bubble
              data={data}
              index={index}
              x={plot.left + xAt(index, data.points, plot.width, bars)}
              top={0}
              width={box.w}
              title={null}
              names={null}
              unit={unit}
              colors={colors}
            />
          ) : null}
        </>
      )}
    </div>
  )
}

// ── Chart ────────────────────────────────────────────────────────────────────

interface DayMark {
  x: number
  series: number
  kind: string
  tone: string | null
  label: string | null
}
/** `marks` of catalogue 8: the days on a line, each at an index that may lie between two points. */
function dayMarks(raw: Json, max: number): DayMark[] {
  if (!Array.isArray(raw)) return []
  return raw.slice(0, max).flatMap((e) => {
    if (!e || typeof e !== 'object' || Array.isArray(e) || typeof e.x !== 'number') return []
    if (e.kind !== 'due' && e.kind !== 'lands') return []
    const series = typeof e.series === 'number' && Number.isInteger(e.series) ? e.series : 0
    const label = typeof e.label === 'string' && e.label ? e.label : null
    return [{ x: e.x, series, kind: e.kind, tone: typeof e.tone === 'string' ? e.tone : null, label }]
  })
}

interface Words {
  key: string
  text: string
  left: number
  top: number
  width: number
  color?: string
}
/** How tall the words over a line are, and how far over the mark or the line they stand. */
const WORDS = 16
const OVER = 6

function Chart({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const host = useHost()
  const measure = useTextWidth()
  const raw = p.raw('series')
  const maxSeries = limit('maxChartSeries', 8)
  const maxPoints = limit('maxChartPoints', 512)
  const been = useMemo(() => chartData(raw, maxSeries, maxPoints), [raw, maxSeries, maxPoints])
  useCut(been.cutSeries, 'Chart', 'series', 'maxChartSeries', maxSeries)
  useCut(been.cutPoints, 'Chart', 'points', 'maxChartPoints', maxPoints)
  const kind = p.en('kind') ?? 'line'
  const bars = kind === 'bar'
  const opposed = bars && p.en('stack') === 'opposed'
  // Before catalogue 8 a line had no way ahead, and no tone.
  const newer = !bars && (host.getState().ready?.catalog ?? HOST_CATALOG) >= 8
  const rawAhead = p.raw('ahead')
  const ahead = useMemo(() => {
    const to = (bars || newer) && rawAhead !== null ? chartData(rawAhead, maxSeries, maxPoints) : null
    return to && !empty(to) && !empty(been) ? to : null
  }, [bars, newer, rawAhead, maxSeries, maxPoints, been])
  const n = been.points
  // The points that were and those to come, on one scale and evenly across the plot.
  const data = useMemo(
    (): ChartData =>
      ahead
        ? {
            ...been,
            points: n + ahead.points,
            series: been.series.map((values, s) => [
              ...values,
              ...(ahead.series[s] ?? Array<null>(ahead.points).fill(null)),
            ]),
          }
        : been,
    [been, ahead, n],
  )
  const cone = ahead && !bars ? coneOf(p.raw('cone'), ahead.points, been.series.length) : null
  const smooth = p.en('curve') !== 'straight'
  const hues = p.strs('hues')
  const rawTones = newer ? p.raw('tones') : null
  const toneOfLine = (s: number) => (Array.isArray(rawTones) ? toneOf(rawTones[s]) : null)
  const toned = data.series.map((_, s) => toneOfLine(s) !== null)
  const colors = data.series.map((_, s) => toneOfLine(s) ?? seriesHue(hues, s))
  // Of bars: one per point, or per series one for all of its bars or one per point. They stay with their points.
  const barTones = bars ? p.raw('tones') : null
  const multi = Array.isArray(raw) && Array.isArray(raw[0])
  const barTone = (s: number, i: number): string | null => {
    if (!Array.isArray(barTones) || i >= n) return null
    const own = multi ? barTones[s] : barTones
    if (!Array.isArray(own)) return toneOf(own)
    const sent = multi ? (raw as Json[][])[s] : (raw as Json[])
    return toneOf(own[i + Math.max(0, (sent?.length ?? 0) - n)])
  }
  const labels = p.strs('labels')
  // The labels follow the points kept: the last ones when the series were cut.
  const total = data.points
  const shownLabels = labels && been.cutPoints && labels.length > total ? labels.slice(-total) : labels
  // Opposed: the first series up from zero, the others down from it, each from where the one before ended.
  const stacks = useMemo(() => (opposed ? opposedStacks(data) : null), [opposed, data])
  const placed = stacks?.to ?? data
  const [lo, hi] = chartRange(
    cone ? { ...data, series: [...data.series, cone.low, cone.high] } : placed,
    bars,
    opposed ? null : p.num('min'),
    p.num('max'),
  )
  const rawMarks = p.raw('thresholds')
  const marks = useMemo(() => thresholds(rawMarks), [rawMarks])
  const axes = p.bool('axes')
  const unit = opt(p, 'unit')
  const legend = p.strs('legend')
  const select = subscribed(p, 'select')
  const gradient = useSvgId('chart')
  const sized = p.num('height') !== null || ((p.num('weight') ?? 0) > 0 && parent === 'column')
  const [ref, box] = useBox({ w: 320, h: 120 })
  const w = box.w
  const h = sized ? box.h : 120

  // The plot inside the box: with axes, the y labels' column at the start and the x labels' row under it.
  let plot: Plot = { left: 0, top: 4, width: w, height: Math.max(1, h - 6) }
  const u = unit ? ` ${unit}` : ''
  const hiText = `${fmt(hi)}${u}`
  const loText = `${fmt(lo)}${u}`
  const rawTicks = p.raw('ticks')
  const ticks = Array.isArray(rawTicks) ? rawTicks : null
  const hasX = axes && (ticks ? ticks.length > 0 : !!shownLabels?.length)
  const hasY = axes && p.bool('yLabels')
  if (axes) {
    const yw = hasY ? Math.max(microWidth(hiText), microWidth(loText)) + 6 : 0
    const xh = hasX ? 18 : 0
    const top = 4 + (hasY ? 7 : 0)
    plot = { left: yw, top, width: Math.max(1, w - yw), height: Math.max(1, h - xh - 7 - top) }
  }
  const highlight = bars ? (p.num('highlight') ?? 0) : 0
  // A bar's value over it: all of them, or none when one is wider than its slot.
  const slot = plot.width / Math.max(1, total)
  const values =
    bars &&
    p.bool('values') &&
    data.series.length === 1 &&
    data.series[0].every((v) => v === null || measure(fmt(v), 'small') <= slot - 2)
  const days = bars ? [] : dayMarks(p.raw('marks'), limit('maxChartMarks', 16))
  const ends = bars ? null : p.raw('endLabels')
  const xOf = (i: number) => plot.left + xAt(i, total, plot.width, bars)
  const yOf = (v: number, at: Plot = plot) => at.top + at.height - ((clamp(v, lo, hi) - lo) / (hi - lo)) * at.height
  const y = (v: number) => yOf(v)
  // Now: on a line's last point, and between the last bar and the first of those to come.
  const nowAt = bars ? plot.left + slot * n : xOf(n - 1)

  const wordsOver = (at: Plot): { words: Words[]; points: (DayMark & { cx: number; cy: number })[] } => {
    const points = days.flatMap((m) => {
      const values = data.series[m.series]
      const v = values ? valueAt(values, m.x) : null
      return v === null ? [] : [{ ...m, cx: xOf(m.x), cy: yOf(v, at) }]
    })
    const words: Words[] = []
    const put = (it: Words) => {
      const touches = words.some(
        (o) =>
          it.left < o.left + o.width + 2 && o.left < it.left + it.width + 2 && Math.abs(it.top - o.top) < WORDS - 1,
      )
      if (!touches) words.push(it)
    }
    points.forEach((m, k) => {
      if (!m.label) return
      const width = measure(m.label, 'smallStrong') + 1
      const left = Math.min(at.left + at.width - width, Math.max(at.left, m.cx - width / 2))
      const color = m.kind === 'lands' ? toneColor(m.tone) : 'var(--nui-text)'
      put({ key: `mark ${k}`, text: m.label, left, top: m.cy - 5 - OVER - WORDS, width, color })
    })
    if (Array.isArray(ends))
      been.series.forEach((values, s) => {
        const text = ends[s]
        if (typeof text !== 'string' || !text) return
        const width = measure(text, 'smallStrong') + 1
        const right = xOf(n - 1) - 10
        // Over the highest its line goes above the words.
        const above = values.flatMap((v, i) => (v !== null && xOf(i) >= right - width - slot ? [yOf(v, at)] : []))
        if (above.length)
          put({ key: `end ${s}`, text, left: right - width, top: Math.min(...above) - OVER - WORDS, width })
      })
    return { words, points }
  }
  // Room over the highest point for what is written there.
  const lift = (at: Plot): number =>
    Math.max(0, ...wordsOver(at).words.map((o) => -o.top), ...wordsOver(at).points.map((m) => 7 - m.cy))
  for (let i = 0; i < 3; i++) {
    const more = lift(plot)
    if (more < 0.5) break
    plot = { ...plot, top: plot.top + more, height: Math.max(1, plot.height - more) }
  }
  if (values) {
    const top = Math.max(plot.top, WORDS + 4)
    plot = { ...plot, height: Math.max(1, plot.height - top + plot.top), top }
  }
  const { words, points } = wordsOver(plot)

  const scrub = useScrub(
    !empty(data),
    (x) => nearest(x - plot.left, total, plot.width, bars),
    select ? (i) => fire(p.node, 'select', [i]) : null,
  )
  const index = scrub.index !== null && scrub.index < total ? scrub.index : null
  const onKeyDown = (e: ReactKeyboardEvent<HTMLElement>) => {
    if (!total) return
    let next: number | null = null
    if (e.key === 'ArrowRight') next = index === null ? 0 : Math.min(total - 1, index + 1)
    else if (e.key === 'ArrowLeft') next = index === null ? total - 1 : Math.max(0, index - 1)
    else if (e.key === 'Home') next = 0
    else if (e.key === 'End') next = total - 1
    else if ((e.key === 'Enter' || e.key === ' ') && index !== null) {
      e.preventDefault()
      fire(p.node, 'select', [index])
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
  const said = [
    describe(been, unit),
    ...(Array.isArray(ends) ? ends : []),
    ...points.map((m) => [m.kind === 'due' ? 'due' : 'lands', m.label].filter(Boolean).join(' ')),
  ].filter((t) => typeof t === 'string' && t)

  return (
    <div {...common(p, parent, 'nui-chart')}>
      <div
        ref={ref}
        className="nui-chart-plot"
        style={sized ? { flex: '1 1 auto', minHeight: 0 } : { height: 120 }}
        role="img"
        aria-label={said.join(', ')}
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
              {hasY ? (
                <>
                  {[plot.top, plot.top + plot.height].map((at) => (
                    <line
                      key={at}
                      className="nui-chart-hairline"
                      x1={plot.left}
                      x2={plot.left + plot.width}
                      y1={at}
                      y2={at}
                    />
                  ))}
                  <text className="nui-chart-text nui-chart-y" x={0} y={plot.top} dominantBaseline="middle">
                    {hiText}
                  </text>
                  <text
                    className="nui-chart-text nui-chart-y"
                    x={0}
                    y={plot.top + plot.height}
                    dominantBaseline="middle"
                  >
                    {loText}
                  </text>
                </>
              ) : null}
              {hasX
                ? (ticks
                    ? placeTicks(ticks, total, xOf, plot)
                    : placeXLabels(shownLabels, total, plot.left, plot.width, w, bars, MICRO_CHAR)
                  ).map((l) => (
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
          {cone ? (
            <path
              className="nui-chart-cone"
              d={conePath(cone, been.series[cone.series][n - 1], n, xOf, y)}
              style={{ fill: colors[cone.series] }}
            />
          ) : null}
          {opposed ? (
            <line
              className="nui-chart-hairline nui-chart-zero"
              x1={plot.left}
              x2={plot.left + plot.width}
              y1={y(0)}
              y2={y(0)}
            />
          ) : null}
          <SeriesShapes
            data={placed}
            stacked={stacks?.from}
            kind={kind}
            lo={lo}
            hi={hi}
            colors={colors}
            plot={plot}
            gradient={gradient}
            smooth={smooth}
            ahead={ahead ? n : undefined}
            toned={toned}
            highlight={highlight}
            toneAt={barTone}
            zeros={p.bool('zeros')}
          />
          {ahead ? (
            <line className="nui-chart-now" x1={nowAt} x2={nowAt} y1={plot.top} y2={plot.top + plot.height} />
          ) : null}
          {marks.map((t, k) => {
            if (t.value < lo || t.value > hi) return null
            const ty = y(t.value)
            const color = toneColor(t.tone)
            return (
              // biome-ignore lint/suspicious/noArrayIndexKey: thresholds are positional
              <g key={k} className="nui-chart-threshold" data-tone={t.tone}>
                <line x1={plot.left} x2={plot.left + plot.width} y1={ty} y2={ty} style={{ stroke: color }} />
                {t.label ? (
                  <text
                    className="nui-chart-text"
                    x={plot.left + plot.width}
                    y={ty - 15 >= 0 ? ty - 3 : ty + 12}
                    textAnchor="end"
                    style={{ fill: color }}
                  >
                    {t.label}
                  </text>
                ) : null}
              </g>
            )
          })}
          {index !== null ? (
            <ReadoutMarks
              data={placed}
              stacked={opposed}
              index={index}
              kind={kind}
              lo={lo}
              hi={hi}
              colors={colors}
              plot={plot}
            />
          ) : null}
        </svg>
        {points.map((m, k) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: marks are positional
          <span key={k} className="nui-chart-day" data-kind={m.kind} style={{ left: m.cx, top: m.cy }}>
            {m.kind === 'due' ? <Diamond /> : <Disc color={toneColor(m.tone)} />}
          </span>
        ))}
        {words.map((o) => (
          <span
            key={o.key}
            className="nui-t-smallStrong nui-chart-words"
            style={{ left: o.left, top: o.top, color: o.color }}
            aria-hidden="true"
          >
            {o.text}
          </span>
        ))}
        {values
          ? data.series[0].map((v, i) =>
              v === null ? null : (
                <span
                  // biome-ignore lint/suspicious/noArrayIndexKey: a bar is its point's index
                  key={i}
                  className="nui-t-small nui-chart-value"
                  style={{ left: xOf(i), top: y(Math.max(v, 0)) - 4 - WORDS }}
                  aria-hidden="true"
                >
                  {fmt(v)}
                </span>
              ),
            )
          : null}
        {index !== null ? (
          <Bubble
            data={data}
            index={index}
            x={xOf(index)}
            top={plot.top}
            width={w}
            title={shownLabels?.[index] ?? null}
            names={legend}
            unit={unit}
            colors={colors}
          />
        ) : null}
      </div>
      {legend?.length ? (
        <div className="nui-data-legend nui-chart-legend">
          {legend.map((name, s) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: legend entries are positional
            <span key={s} className="nui-data-legend-item nui-t-small">
              <span className="nui-dot8" style={{ background: colors[s] ?? seriesHue(hues, s) }} />
              <span>{name}</span>
            </span>
          ))}
        </div>
      ) : null}
    </div>
  )
}

interface Cone {
  series: number
  low: number[]
  high: number[]
}
/** How sure the way ahead is: null when it isn't as long as the way ahead, or holds something that is no number. */
function coneOf(raw: Json, points: number, series: number): Cone | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null
  const whole = (v: Json): v is number[] =>
    Array.isArray(v) && v.length === points && v.every((x) => typeof x === 'number' && Number.isFinite(x))
  const at = raw.series ?? 0
  if (typeof at !== 'number' || !Number.isInteger(at) || at < 0 || at >= series) return null
  return whole(raw.low) && whole(raw.high) ? { series: at, low: raw.low, high: raw.high } : null
}
function conePath(cone: Cone, from: number | null, n: number, x: (i: number) => number, y: (v: number) => number) {
  const at = (v: number, i: number) => `${x(n + i).toFixed(2)} ${y(v).toFixed(2)}`
  const start = from === null || from === undefined ? '' : `${x(n - 1).toFixed(2)} ${y(from).toFixed(2)}L`
  return `M${start}${cone.high.map(at).join('L')}L${cone.low.map(at).reverse().join('L')}Z`
}

/** The words `ticks` puts under the plot: each under its point, inside the plot, 8 px from the one before. */
function placeTicks(raw: Json[], points: number, x: (i: number) => number, plot: Plot) {
  const out: { index: number; text: string; left: number }[] = []
  let end = Number.NEGATIVE_INFINITY
  raw.forEach((e, index) => {
    if (!e || typeof e !== 'object' || Array.isArray(e)) return
    if (typeof e.x !== 'number' || typeof e.label !== 'string' || e.x < 0 || e.x > points - 1) return
    const width = microWidth(e.label)
    const left = Math.min(plot.left + plot.width - width, Math.max(plot.left, x(e.x) - width / 2))
    if (left < end + 8) return
    end = left + width
    out.push({ index, text: e.label, left })
  })
  return out
}

// ── Gauge ────────────────────────────────────────────────────────────────────

function Gauge({ p, parent }: NodeProps): ReactNode {
  const value = clamp(p.num('value') ?? 0, 0, 1)
  const half = p.en('kind') === 'half'
  const size = Math.max(8, p.num('size') ?? 64)
  const label = opt(p, 'label')
  const shown = p.str('text') ?? percent(value)
  const rawMarks = p.raw('thresholds')
  const marks = useMemo(() => gaugeThresholds(rawMarks), [rawMarks])
  const level = gaugeLevel(value, marks)
  const color =
    level === 2
      ? 'var(--nui-destructive-text)'
      : level === 1
        ? 'var(--nui-warning)'
        : (hueColor(p.en('hue')) ?? 'var(--nui-text-secondary)')
  const stroke = Math.max(4, size * 0.1)
  const r = (size - stroke) / 2
  const c = size / 2
  const height = half ? Number((size * 0.55).toFixed(2)) : size
  const labelInside = !half && size >= 64
  const attrs = common(p, parent, 'nui-gauge')
  const textStyle: CSSProperties = {
    fontSize: size * 0.22,
    lineHeight: `${size * 0.27}px`,
    padding: `0 ${stroke + 2}px`,
  }
  let arc: ReactNode = null
  if (value > 0) {
    arc = half ? (
      <path
        className="nui-gauge-arc"
        d={arcPath(c, c, r, 180, 180 + 180 * value)}
        style={{ stroke: color, strokeWidth: stroke }}
      />
    ) : value >= 1 ? (
      <circle className="nui-gauge-arc" cx={c} cy={c} r={r} style={{ stroke: color, strokeWidth: stroke }} />
    ) : (
      <path
        className="nui-gauge-arc"
        d={arcPath(c, c, r, -90, -90 + 360 * value)}
        style={{ stroke: color, strokeWidth: stroke }}
      />
    )
  }
  return (
    <div
      {...attrs}
      role="img"
      aria-label={attrs['aria-label'] ?? (label ? `${label}, ${percent(value)}` : percent(value))}
      data-kind={half ? 'half' : 'ring'}
      data-level={level}
    >
      <div className="nui-gauge-dial" style={{ width: size, height }}>
        <svg width={size} height={height} aria-hidden="true" focusable="false">
          {half ? (
            <path className="nui-gauge-track" d={arcPath(c, c, r, 180, 360)} style={{ strokeWidth: stroke }} />
          ) : (
            <circle className="nui-gauge-track" cx={c} cy={c} r={r} style={{ strokeWidth: stroke }} />
          )}
          {arc}
        </svg>
        <div className="nui-gauge-face">
          <span className="nui-gauge-text" style={textStyle}>
            {shown}
          </span>
          {labelInside && label ? <span className="nui-t-micro nui-keepcase nui-gauge-label">{label}</span> : null}
        </div>
      </div>
      {!labelInside && label ? <span className="nui-t-micro nui-keepcase nui-gauge-label">{label}</span> : null}
    </div>
  )
}

// ── Meter ────────────────────────────────────────────────────────────────────

const STATE_WORDS: Record<PartState, string> = {
  done: 'done',
  review: 'in review',
  doing: 'in progress',
  todo: 'to do',
}

function Meter({ p, parent }: NodeProps): ReactNode {
  const raw = p.raw('values')
  const maxSegments = limit('maxMeterSegments', 16)
  useCut(Array.isArray(raw) && raw.length > maxSegments, 'Meter', 'segments', 'maxMeterSegments', maxSegments)
  const values = useMemo(() => meterValues(raw, maxSegments), [raw, maxSegments])
  const total = p.num('max')
  const [barRef, box] = useBox({ w: 320, h: 8 })
  const hues = p.strs('hues')
  const labels = p.strs('labels')
  const thickness = Math.max(1, p.num('thickness') ?? 8)
  const tones = p.strs('tones')
  const states = p.raw('states')
  const colorOf = (i: number) => toneOf(tones?.[i]) ?? (hues?.[i] === 'none' ? hueOf('none') : seriesHue(hues, i))
  /** Of catalogue 8: null is a segment as before, solid. */
  const stateAt = (i: number): PartState | null => {
    const name = Array.isArray(states) ? states[i] : null
    return typeof name === 'string' && name ? stateOf(name) : null
  }
  const paint = (i: number) => {
    const state = stateAt(i)
    return state ? stateFill(state, colorOf(i)) : colorOf(i)
  }
  const fire = useFire()
  const inRow = useContext(ItemContext) !== null
  const live = subscribed(p, 'select') && !inRow
  const picked = p.num('selected')
  const quiet = (i: number) => (picked !== null && values[picked] !== undefined && picked !== i ? 0.35 : undefined)
  const shownTotal = total !== null && total > 0 ? total : values.reduce((a, b) => a + b, 0)
  const description = [
    ...values.map((v, i) =>
      [labels?.[i], stateAt(i) && STATE_WORDS[stateAt(i) as PartState], fmt(v)].filter(Boolean).join(' '),
    ),
    `total ${fmt(shownTotal)}`,
  ].join(', ')
  // The segments in turn, 2 px of the background between them, then what is left as the track. Their corners are 2 px, or a
  // third of the shorter side where that is less (a mark 3 px wide: 1): a radius in % would be an ellipse.
  const share = (px: number) => `${Number(((px / box.w) * 100).toFixed(3))}%`
  const pieces = meterParts(values, total, box.w).map(({ segment, from, width }) => {
    const place: CSSProperties = {
      insetInlineStart: share(from),
      width: share(width),
      borderRadius: Number(barCorner(width, thickness, 1 / 3).toFixed(3)),
    }
    if (segment === null)
      return <span key="track" className="nui-meter-piece nui-meter-track" data-track="" style={place} />
    return (
      <span
        key={segment}
        className="nui-meter-piece"
        data-segment={segment}
        data-state={stateAt(segment) ?? undefined}
        style={{ ...place, background: paint(segment), opacity: quiet(segment) }}
      >
        {stateAt(segment) === 'doing' ? <Lines color={colorOf(segment)} /> : null}
      </span>
    )
  })
  // A tap goes to the nearest segment, never to the empty track.
  const onClick = (e: ReactMouseEvent<HTMLElement>) => {
    const { x } = pointIn(e, e.currentTarget)
    const all = meterParts(values, total, box.w).filter((part) => part.segment !== null)
    const far = (part: { from: number; width: number }) => Math.max(part.from - x, 0, x - part.from - part.width)
    const hit = all.reduce<(typeof all)[number] | null>((a, b) => (a && far(a) <= far(b) ? a : b), null)
    if (!hit) return
    e.stopPropagation()
    fire(p.node, 'select', [hit.segment as number])
  }
  const attrs = common(p, parent, 'nui-meter')
  return (
    <div {...attrs} role="img" aria-label={attrs['aria-label'] ?? description}>
      {/* biome-ignore lint/a11y/noStaticElementInteractions: its legend's entries are the buttons */}
      {/* biome-ignore lint/a11y/useKeyWithClickEvents: its legend's entries are the buttons */}
      <div ref={barRef} className="nui-meter-bar" style={{ height: thickness }} onClick={live ? onClick : undefined}>
        {pieces}
      </div>
      {p.bool('legend') && values.length ? (
        <div className="nui-data-legend nui-meter-legend">
          {values.map((v, i) => (
            <span
              // biome-ignore lint/suspicious/noArrayIndexKey: segments are positional
              key={i}
              className="nui-data-legend-item nui-t-small"
              style={{ opacity: quiet(i) }}
              {...stepTap(live, i, (k) => fire(p.node, 'select', [k]))}
            >
              <span
                className="nui-dot8"
                style={{
                  background: paint(i),
                  boxShadow: stateAt(i) === 'doing' ? `inset 0 0 0 1.5px ${colorOf(i)}` : undefined,
                }}
              />
              {labels?.[i] ? <span>{labels[i]}</span> : null}
              <span className="nui-data-legend-value nui-tnum">{fmt(v)}</span>
            </span>
          ))}
        </div>
      ) : null}
    </div>
  )
}

// ── Steps ────────────────────────────────────────────────────────────────────

/**
 * A step's 20 px marker: done, a filled success circle with a check; active, a 2 px ring in the ink around a filled
 * centre; pending, a 1.5 px ring in the control edge; blocked, a warning ring with a pause; failed, a filled
 * destructive circle with an ×; skipped, a faint ring with a dash.
 */
function StepMarker({ state }: { state: StepState }): ReactNode {
  let inner: ReactNode
  switch (state) {
    case 'done':
      inner = (
        <>
          <circle cx={10} cy={10} r={10} style={{ fill: 'var(--nui-success)' }} />
          <path d="M6 10.25L8.75 13L14 7.25" className="nui-step-mark" style={{ stroke: 'var(--nui-canvas)' }} />
        </>
      )
      break
    case 'active':
      inner = (
        <>
          <circle
            cx={10}
            cy={10}
            r={9}
            className="nui-step-ring"
            style={{ stroke: 'var(--nui-text)', strokeWidth: 2 }}
          />
          <circle cx={10} cy={10} r={4} style={{ fill: 'var(--nui-text)' }} />
        </>
      )
      break
    case 'blocked':
      inner = (
        <>
          <circle
            cx={10}
            cy={10}
            r={9.25}
            className="nui-step-ring"
            style={{ stroke: 'var(--nui-warning)', strokeWidth: 1.5 }}
          />
          <path d="M8.25 7V13M11.75 7V13" className="nui-step-mark" style={{ stroke: 'var(--nui-warning)' }} />
        </>
      )
      break
    case 'failed':
      inner = (
        <>
          <circle cx={10} cy={10} r={10} style={{ fill: 'var(--nui-destructive)' }} />
          <path d="M7 7L13 13M13 7L7 13" className="nui-step-mark" style={{ stroke: 'var(--nui-canvas)' }} />
        </>
      )
      break
    case 'skipped':
      inner = (
        <>
          <circle
            cx={10}
            cy={10}
            r={9.25}
            className="nui-step-ring"
            style={{ stroke: 'var(--nui-faint)', strokeWidth: 1.5 }}
          />
          <path d="M6.5 10H13.5" className="nui-step-mark" style={{ stroke: 'var(--nui-faint)' }} />
        </>
      )
      break
    default:
      // A pending ring is a control's edge, not a hairline: it must show on the canvas (as on Android).
      inner = (
        <circle
          cx={10}
          cy={10}
          r={9.25}
          className="nui-step-ring"
          style={{ stroke: 'var(--nui-input-edge)', strokeWidth: 1.5 }}
        />
      )
  }
  return (
    <svg
      className="nui-step-marker"
      width={20}
      height={20}
      viewBox="0 0 20 20"
      data-state={state}
      aria-hidden="true"
      focusable="false"
    >
      {inner}
    </svg>
  )
}

/** A step's tap: a button when `select` is subscribed. */
function stepTap(select: boolean, index: number, tap: (i: number) => void, role?: string) {
  if (!select) return { role }
  return {
    role: 'button',
    tabIndex: 0,
    onClick: () => tap(index),
    onKeyDown: (e: ReactKeyboardEvent<HTMLElement>) => {
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault()
        tap(index)
      }
    },
  }
}

function Steps({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const raw = p.raw('items')
  const max = limit('maxStepsItems', 64)
  useCut(Array.isArray(raw) && raw.length > max, 'Steps', 'items', 'maxStepsItems', max)
  const steps = useMemo(() => stepItems(raw, max), [raw, max])
  const compact = p.bool('compact')
  const select = subscribed(p, 'select')
  const tap = (i: number) => fire(p.node, 'select', [i])
  const horizontal = p.en('axis') === 'horizontal'
  const attrs = common(p, parent, 'nui-steps')
  return (
    <div {...attrs} data-axis={horizontal ? 'horizontal' : 'vertical'} role={select ? 'group' : 'list'}>
      {horizontal ? (
        <HorizontalSteps steps={steps} compact={compact} select={select} tap={tap} />
      ) : (
        steps.map((step, i) => {
          const last = i === steps.length - 1
          const active = step.state === 'active'
          return (
            <div
              // biome-ignore lint/suspicious/noArrayIndexKey: steps are positional
              key={i}
              className="nui-step"
              data-index={i}
              data-state={step.state}
              {...stepTap(select, i, tap, 'listitem')}
            >
              <div className="nui-step-rail">
                <StepMarker state={step.state} />
                {last ? null : <span className="nui-step-link" data-done={doneLink(steps, i) || undefined} />}
              </div>
              <div className="nui-step-body" data-last={last || undefined}>
                <span
                  className={`${active ? 'nui-t-strong' : 'nui-t-body'} nui-step-title`}
                  data-quiet={quietStep(step.state) || undefined}
                  data-skipped={step.state === 'skipped' || undefined}
                >
                  {step.title}
                  <span className="nui-sr">, {stepStateName(step.state)}</span>
                </span>
                {!compact && active && step.progress !== null ? (
                  <span
                    className="nui-step-progress"
                    role="progressbar"
                    aria-valuemin={0}
                    aria-valuemax={100}
                    aria-valuenow={Math.round(step.progress * 100)}
                  >
                    <span style={{ width: `${step.progress * 100}%` }} />
                  </span>
                ) : null}
                {!compact && step.detail ? <span className="nui-t-small nui-step-detail">{step.detail}</span> : null}
              </div>
            </div>
          )
        })
      )}
    </div>
  )
}

function HorizontalSteps({
  steps,
  compact,
  select,
  tap,
}: {
  steps: Step[]
  compact: boolean
  select: boolean
  tap: (i: number) => void
}): ReactNode {
  const scroller = useRef<HTMLDivElement | null>(null)
  const focus = focusStep(steps)
  // When the steps do not fit, the active one in view: its slot as near the middle as the row allows.
  useLayoutEffect(() => {
    const el = scroller.current
    if (!el || el.scrollWidth <= el.clientWidth) return
    const child = el.children[focus] as HTMLElement | undefined
    if (!child) return
    const left = child.offsetLeft - el.offsetLeft + child.offsetWidth / 2 - el.clientWidth / 2
    el.scrollLeft = clamp(left, 0, el.scrollWidth - el.clientWidth)
  }, [focus])
  return (
    <div className="nui-steps-row" ref={scroller}>
      {steps.map((step, i) => {
        const active = step.state === 'active'
        const before = i === 0 ? 'transparent' : doneLink(steps, i - 1) ? 'var(--nui-success)' : 'var(--nui-hairline)'
        const after =
          i === steps.length - 1 ? 'transparent' : doneLink(steps, i) ? 'var(--nui-success)' : 'var(--nui-hairline)'
        return (
          <div
            // biome-ignore lint/suspicious/noArrayIndexKey: steps are positional
            key={i}
            className="nui-hstep"
            data-index={i}
            data-state={step.state}
            {...stepTap(select, i, tap, 'listitem')}
          >
            <div className="nui-hstep-track">
              <span className="nui-hstep-line" data-side="before" style={{ background: before }} />
              <StepMarker state={step.state} />
              <span className="nui-hstep-line" data-side="after" style={{ background: after }} />
            </div>
            <span
              className={`${active ? 'nui-t-smallStrong' : 'nui-t-small'} nui-step-title nui-hstep-title`}
              data-quiet={quietStep(step.state) || undefined}
              data-skipped={step.state === 'skipped' || undefined}
            >
              {step.title}
              <span className="nui-sr">, {stepStateName(step.state)}</span>
            </span>
            {!compact && step.detail ? (
              <span className="nui-t-micro nui-keepcase nui-hstep-detail">{step.detail}</span>
            ) : null}
          </div>
        )
      })}
    </div>
  )
}

// ── Waveform ─────────────────────────────────────────────────────────────────

/** The bars as one path: each a 2 px rounded rect, centred on the middle line. */
function barsPath(heights: number[], left: number, height: number): string {
  let d = ''
  const r = WAVE_BAR / 2
  for (let i = 0; i < heights.length; i++) {
    const bh = Math.min(height, Math.max(2, heights[i] * height))
    const x = Number((left + i * (WAVE_BAR + WAVE_GAP)).toFixed(2))
    const top = Number(((height - bh) / 2).toFixed(2))
    const bottom = Number((top + bh).toFixed(2))
    d += `M${x} ${top + r}A${r} ${r} 0 0 1 ${x + WAVE_BAR} ${top + r}V${bottom - r}A${r} ${r} 0 0 1 ${x} ${bottom - r}Z`
  }
  return d
}

function Waveform({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const raw = p.raw('peaks')
  const max = limit('maxWaveformPeaks', 1024)
  useCut(Array.isArray(raw) && raw.length > max, 'Waveform', 'peaks', 'maxWaveformPeaks', max)
  const peaks = useMemo(() => wavePeaks(raw, max), [raw, max])
  const rawMarkers = p.raw('markers')
  const markers = useMemo(() => waveMarkers(rawMarkers, max), [rawMarkers, max])
  const given = p.num('progress')
  const progress = given === null ? null : clamp(given, 0, 1)
  const color = hueColor(p.en('hue')) ?? 'var(--nui-text-secondary)'
  const select = subscribed(p, 'select')
  const sized = p.num('height') !== null
  const [ref, box] = useBox({ w: 320, h: 40 })
  const w = box.w
  const h = sized ? box.h : 40
  const clip = useSvgId('wave')
  // Under the pointer while it moves; after a release, until the script's next progress (or a second).
  const [dragged, setDragged] = useState<number | null>(null)
  const [released, setReleased] = useState<number | null>(null)
  const pressed = useRef(false)
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new progress from the script replaces the release
  useEffect(() => setReleased(null), [progress])
  useEffect(() => {
    if (released === null) return
    const timer = setTimeout(() => setReleased(null), 1000)
    return () => clearTimeout(timer)
  }, [released])
  const shown = dragged ?? released ?? progress
  const fraction = (x: number) => Number(clamp(x / w, 0, 1).toFixed(4))
  const send = (f: number) => {
    setReleased(f)
    fire(p.node, 'select', [f])
  }
  const handlers: PointerHandlers = select
    ? {
        onPointerDown: (e) => {
          if (e.button > 0) return
          pressed.current = true
          capture(e)
          setDragged(fraction(localX(e)))
        },
        onPointerMove: (e) => {
          if (pressed.current) setDragged(fraction(localX(e)))
        },
        onPointerUp: (e) => {
          if (!pressed.current) return
          pressed.current = false
          setDragged(null)
          send(fraction(localX(e)))
        },
        onPointerCancel: () => {
          pressed.current = false
          setDragged(null)
        },
      }
    : {}
  const onKeyDown = (e: ReactKeyboardEvent<HTMLElement>) => {
    const at = shown ?? 0
    let next: number | null = null
    if (e.key === 'ArrowRight') next = Math.min(1, at + 0.05)
    else if (e.key === 'ArrowLeft') next = Math.max(0, at - 0.05)
    else if (e.key === 'Home') next = 0
    else if (e.key === 'End') next = 1
    if (next === null) return
    e.preventDefault()
    send(Number(next.toFixed(4)))
  }
  const count = waveBars(w)
  const heights = resample(peaks, count)
  const used = count * WAVE_BAR + Math.max(0, count - 1) * WAVE_GAP
  const d = barsPath(heights, (w - used) / 2, h)
  const at = shown === null ? 0 : shown * w
  const attrs = common(p, parent, 'nui-wave', sized ? undefined : { height: 40 })
  const name = attrs['aria-label'] ?? 'Waveform'
  // A slider when a tap seeks, else a picture.
  const a11y = select
    ? {
        role: 'slider',
        'aria-label': name,
        'aria-valuemin': 0,
        'aria-valuemax': 100,
        'aria-valuenow': Math.round((shown ?? 0) * 100),
        tabIndex: 0,
        onKeyDown,
      }
    : { role: 'img', 'aria-label': name }
  return (
    <div {...attrs} ref={ref} {...a11y} data-select={select || undefined} {...handlers}>
      <svg width={w} height={h} data-bars={count} aria-hidden="true" focusable="false">
        {shown === null ? (
          <path className="nui-wave-bars" d={d} style={{ fill: color }} />
        ) : (
          <>
            <defs>
              <clipPath id={clip}>
                <rect x={0} y={0} width={at} height={h} />
              </clipPath>
            </defs>
            <path className="nui-wave-bars" d={d} style={{ fill: 'var(--nui-faint)' }} />
            <path className="nui-wave-bars nui-wave-played" d={d} clipPath={`url(#${clip})`} style={{ fill: color }} />
            <line className="nui-wave-playhead" x1={at} x2={at} y1={0} y2={h} />
          </>
        )}
        {markers.map((m, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: markers are positional
          <circle key={i} className="nui-wave-marker" cx={clamp(m * w, 2, Math.max(2, w - 2))} cy={2} r={2} />
        ))}
      </svg>
    </div>
  )
}

export const DATA_COMPONENTS: Record<string, NodeComponent> = {
  Stat,
  Chart,
  Gauge,
  Meter,
  Steps,
  Waveform,
}
