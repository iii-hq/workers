/**
 * Catalogue 3's data types (projects/native-ui-catalog-3 design.md): Stat, Chart, Gauge, Meter, Steps and
 * Waveform, drawn whole by the host (no node per point) as SVG and a little HTML (Gauge and Steps
 * by the plain components of plain.tsx, and a Chart with the pieces of plain-chart.tsx). Plots size themselves from their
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
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import type { Json } from '../host/catalog'
import { HOST_CATALOG } from '../host/host'
import { markTone, type ToneName } from './colors'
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
  BACKDROP_MIN,
  barCorner,
  type ChartData,
  chartData,
  chartRange,
  clamp,
  describe,
  empty,
  fmt,
  gaugeThresholds,
  limit,
  meterParts,
  meterValues,
  nearest,
  placeXLabels,
  resample,
  sparkRange,
  stepItems,
  thresholds,
  valueAt,
  WAVE_BAR,
  WAVE_GAP,
  waveBars,
  waveMarkers,
  wavePeaks,
  xAt,
} from './data-math'
import { useTextWidth } from './measure'
import type { NodeComponent, NodeProps } from './node'
import { Diamond, Disc, hueOf, Lines, stateFill, toneOf } from './parts'
import { Gauge, Steps, stepTap } from './plain'
import {
  type Box,
  Bubble,
  capture,
  localX,
  MICRO_CHAR,
  microWidth,
  type Plot,
  type PointerHandlers,
  ReadoutMarks,
  SeriesShapes,
  spokenTones,
  useBox,
  useScrub,
  useSvgId,
  withUnit,
} from './plain-chart'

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
  // Before catalogue 8 a line had no way ahead, and no tone.
  const newer = !bars && (host.getState().ready?.catalog ?? HOST_CATALOG) >= 8
  const rawAhead = p.raw('ahead')
  const ahead = useMemo(() => {
    const to = newer && rawAhead !== null ? chartData(rawAhead, maxSeries, maxPoints) : null
    return to && !empty(to) && !empty(been) ? to : null
  }, [newer, rawAhead, maxSeries, maxPoints, been])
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
  const cone = ahead ? coneOf(p.raw('cone'), ahead.points, been.series.length) : null
  const smooth = p.en('curve') !== 'straight'
  const hues = p.strs('hues')
  const rawTones = newer ? p.raw('tones') : null
  const toneOfLine = (s: number) => (Array.isArray(rawTones) ? toneOf(rawTones[s]) : null)
  const toned = data.series.map((_, s) => toneOfLine(s) !== null)
  const colors = data.series.map((_, s) => toneOfLine(s) ?? seriesHue(hues, s))
  // Of bars: one per point, or per series one for all of its bars or one per point. They stay with their points.
  const barTones = bars ? p.raw('tones') : null
  const multi = Array.isArray(raw) && Array.isArray(raw[0])
  const barTone = (s: number, i: number): ToneName | null => {
    if (!Array.isArray(barTones)) return null
    const own = multi ? barTones[s] : barTones
    if (!Array.isArray(own)) return markTone(own)
    const sent = multi ? (raw as Json[][])[s] : (raw as Json[])
    return markTone(own[i + Math.max(0, (sent?.length ?? 0) - n)])
  }
  const pointTones = barTones ? data.series.map((values, s) => values.map((_, i) => barTone(s, i))) : null
  const labels = p.strs('labels')
  // The labels follow the points kept: the last ones when the series were cut.
  const total = data.points
  const shownLabels = labels && been.cutPoints && labels.length > total ? labels.slice(-total) : labels
  const [lo, hi] = chartRange(
    cone ? { ...data, series: [...data.series, cone.low, cone.high] } : data,
    bars,
    p.num('min'),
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
    describe(been, unit) + spokenTones(been, pointTones, withUnit(unit), shownLabels, legend),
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
          <SeriesShapes
            data={data}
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
            tones={pointTones}
            zeros={p.bool('zeros')}
          />
          {ahead ? (
            <line className="nui-chart-now" x1={xOf(n - 1)} x2={xOf(n - 1)} y1={plot.top} y2={plot.top + plot.height} />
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
            <ReadoutMarks data={data} index={index} kind={kind} lo={lo} hi={hi} colors={colors} plot={plot} />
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
            format={withUnit(unit)}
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
    const bar = e.currentTarget.getBoundingClientRect()
    const x = e.clientX - bar.left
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
              {...stepTap(live ? (k) => fire(p.node, 'select', [k]) : undefined, i)}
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
  Chart,
  Gauge: GaugeNode,
  Meter,
  Steps: StepsNode,
  Waveform,
}
