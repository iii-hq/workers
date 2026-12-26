/**
 * Catalogue 3's data types (projects/native-ui-catalog-3 design.md): Stat, Chart, Gauge, Meter, Steps and
 * Waveform, drawn whole by the host (no node per point) as SVG and a little HTML (Chart, Gauge, Meter
 * and Steps by the plain components of parts.tsx, read here from their nodes). Plots size themselves from their
 * box (ResizeObserver; 320 px wide where nothing measures, as under jsdom). A press or a drag over a Chart or a Stat's
 * chart shows the readout and sends `select [index]` on release; a Waveform sends `select [fraction]`; a tap on a
 * step sends `select [index]`. Catalogue 4's chart style: lines smooth unless a Chart says `curve: straight`, areas
 * with a fading gradient, and a Stat's series as its backdrop (`chart: backdrop`).
 */

import {
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import type { Json } from '../host/catalog'
import {
  common,
  hueColor,
  Icon,
  type Props,
  seriesHue,
  subscribed,
  toneColor,
  useFire,
  useHost,
  usePress,
} from './core'
import {
  BACKDROP_MIN,
  type ChartData,
  chartData,
  clamp,
  describe,
  empty,
  gaugeThresholds,
  limit,
  meterValues,
  nearest,
  resample,
  sparkRange,
  stepItems,
  thresholds,
  WAVE_BAR,
  WAVE_GAP,
  waveBars,
  waveMarkers,
  wavePeaks,
  xAt,
} from './data-math'
import type { NodeComponent, NodeProps } from './node'
import { Gauge, Meter, Steps } from './parts'
import {
  type Box,
  Bubble,
  Chart,
  type ChartProps,
  type ChartTones,
  capture,
  localX,
  type Plot,
  type PointerHandlers,
  ReadoutMarks,
  SeriesShapes,
  useBox,
  useScrub,
  useSvgId,
  withUnit,
} from './parts-chart'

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
              format={withUnit(unit)}
              colors={colors}
            />
          ) : null}
        </>
      )}
    </div>
  )
}

// ── Chart ────────────────────────────────────────────────────────────────────

/** `tones` as the series kept: its points are the last `points` given. */
function keptTones(raw: Json, flat: boolean, cut: (length: number) => number): ChartTones | null {
  if (!Array.isArray(raw)) return null
  const last = (list: Json[]) => list.slice(cut(list.length))
  return (flat ? last(raw) : raw.map((e) => (Array.isArray(e) ? last(e) : e))) as ChartTones
}

function ChartNode({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const raw = p.raw('series')
  const maxSeries = limit('maxChartSeries', 8)
  const maxPoints = limit('maxChartPoints', 512)
  const data = useMemo(() => chartData(raw, maxSeries, maxPoints), [raw, maxSeries, maxPoints])
  useCut(data.cutSeries, 'Chart', 'series', 'maxChartSeries', maxSeries)
  useCut(data.cutPoints, 'Chart', 'points', 'maxChartPoints', maxPoints)
  // One series as `number[]` stays that way: `tones` is then one per point.
  const flat = !(Array.isArray(raw) && raw.some((e) => Array.isArray(e)))
  const series = useMemo(() => (flat ? (data.series[0] ?? []) : data.series), [data, flat])
  const hues = p.strs('hues')
  const legend = p.strs('legend')
  const colors = Array.from({ length: Math.max(data.series.length, legend?.length ?? 0) }, (_, s) => seriesHue(hues, s))
  // The labels and the tones follow the points kept: the last ones when the series were cut.
  const cut = (length: number) => (data.cutPoints && length > data.points ? length - data.points : 0)
  const labels = p.strs('labels')
  const rawMarks = p.raw('thresholds')
  const marks = useMemo(() => thresholds(rawMarks), [rawMarks])
  const height = p.num('height')
  const select = subscribed(p, 'select')
  return (
    <Chart
      {...common(p, parent, '')}
      series={series}
      kind={(p.en('kind') ?? 'line') as ChartProps['kind']}
      colors={colors}
      tones={keptTones(p.raw('tones'), flat, cut)}
      labels={labels?.slice(cut(labels.length))}
      height={height === null ? undefined : height >= 0 ? height : 'fill'}
      min={p.num('min')}
      max={p.num('max')}
      axes={p.bool('axes')}
      unit={opt(p, 'unit')}
      legend={legend}
      thresholds={marks}
      smooth={p.en('curve') !== 'straight'}
      onSelect={select ? (i) => fire(p.node, 'select', [i]) : undefined}
    />
  )
}

// ── Gauge ────────────────────────────────────────────────────────────────────

function GaugeNode({ p, parent }: NodeProps): ReactNode {
  const rawMarks = p.raw('thresholds')
  const marks = useMemo(() => gaugeThresholds(rawMarks), [rawMarks])
  return (
    <Gauge
      {...common(p, parent, '')}
      value={p.num('value') ?? 0}
      kind={p.en('kind') === 'half' ? 'half' : 'ring'}
      size={p.num('size') ?? 64}
      label={opt(p, 'label')}
      text={p.str('text')}
      thresholds={marks}
      color={hueColor(p.en('hue'))}
    />
  )
}

// ── Meter ────────────────────────────────────────────────────────────────────

function MeterNode({ p, parent }: NodeProps): ReactNode {
  const raw = p.raw('values')
  const maxSegments = limit('maxMeterSegments', 16)
  useCut(Array.isArray(raw) && raw.length > maxSegments, 'Meter', 'segments', 'maxMeterSegments', maxSegments)
  const values = useMemo(() => meterValues(raw, maxSegments), [raw, maxSegments])
  const hues = p.strs('hues')
  const labels = p.strs('labels')
  return (
    <Meter
      {...common(p, parent, '')}
      segments={values.map((value, i) => ({ value, color: seriesHue(hues, i), label: labels?.[i] }))}
      max={p.num('max')}
      thickness={p.num('thickness') ?? 8}
      legend={p.bool('legend')}
    />
  )
}

// ── Steps ────────────────────────────────────────────────────────────────────

function StepsNode({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const raw = p.raw('items')
  const max = limit('maxStepsItems', 64)
  useCut(Array.isArray(raw) && raw.length > max, 'Steps', 'items', 'maxStepsItems', max)
  const steps = useMemo(() => stepItems(raw, max), [raw, max])
  const select = subscribed(p, 'select')
  return (
    <Steps
      {...common(p, parent, '')}
      steps={steps}
      axis={p.en('axis') === 'horizontal' ? 'horizontal' : 'vertical'}
      compact={p.bool('compact')}
      onSelect={select ? (i) => fire(p.node, 'select', [i]) : undefined}
    />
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
  Chart: ChartNode,
  Gauge: GaugeNode,
  Meter: MeterNode,
  Steps: StepsNode,
  Waveform,
}
