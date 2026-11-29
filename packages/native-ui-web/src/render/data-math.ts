/**
 * The data types' pure parts (catalogue 3, projects/native-ui-catalog-3 design.md): series, ranges, x positions,
 * thresholds, gauge levels, meter ends, steps and waveform resampling. The same rules as the Android host's
 * ChartMath, GaugeMath, StepsMath and WaveMath, so the three hosts draw the same picture from the same props.
 */

import type { Json } from '../host/catalog'
import { catalog } from '../host/catalog'

// ── Numbers ──────────────────────────────────────────────────────────────────

/** A wire number (finite) or null. */
export function num(v: Json | undefined): number | null {
  return typeof v === 'number' && Number.isFinite(v) ? v : null
}

/** A list of numbers with gaps: each entry a number, or null (a null, or anything that isn't a number). */
export function numbers(v: Json | undefined): (number | null)[] | null {
  return Array.isArray(v) ? v.map((x) => num(x)) : null
}

/**
 * A number as the host writes it in a label (an axis, a readout, a legend): whole numbers without decimals, others
 * with up to two, trailing zeros dropped; `-0` is `0`. Locale-free, as the script's own numbers are.
 */
export function fmt(v: number): string {
  if (!Number.isFinite(v)) return ''
  const r = Math.round(v * 100) / 100
  if (Number.isInteger(r)) return String(r === 0 ? 0 : r)
  return r.toFixed(2).replace(/0+$/, '').replace(/\.$/, '')
}

/** `v` within lo..hi (a bound itself at the edges, so -0 comes back as 0). */
export function clamp(v: number, lo: number, hi: number): number {
  return v <= lo ? lo : v >= hi ? hi : v
}

const HUE_NAMES = ['blue', 'purple', 'teal', 'green', 'amber', 'rose'] as const

/** The hue name of series or segment `i`: its name in `hues`, else blue, purple, teal, green, amber, rose in turn. */
export function seriesHueName(i: number, hues: (string | null)[] | null): string {
  const named = hues?.[i]
  if (named && (HUE_NAMES as readonly string[]).includes(named)) return named
  return HUE_NAMES[((i % 6) + 6) % 6]
}

/** One of catalog.json › limits. */
export function limit(name: string, fallback: number): number {
  return catalog.limits[name] ?? fallback
}

// ── Chart and Stat ───────────────────────────────────────────────────────────

/** The series as drawn (null for a gap), all `points` long, and whether the limits cut them. */
export interface ChartData {
  series: (number | null)[][]
  points: number
  cutSeries: boolean
  cutPoints: boolean
}

/**
 * `series`: `number[]` (one series) or `number[][]` (one per series; an entry that isn't a list is skipped), nulls as
 * gaps. The first `maxSeries` series and the last `maxPoints` points are kept; series shorter than the longest end in
 * gaps.
 */
export function chartData(raw: Json | undefined, maxSeries: number, maxPoints: number): ChartData {
  if (!Array.isArray(raw)) return { series: [], points: 0, cutSeries: false, cutPoints: false }
  let all: (number | null)[][] = raw.some((e) => Array.isArray(e))
    ? raw.flatMap((e) => (Array.isArray(e) ? [e.map((x) => num(x))] : []))
    : [raw.map((x) => num(x))]
  const cutSeries = all.length > maxSeries
  if (cutSeries) all = all.slice(0, maxSeries)
  const n = all.reduce((m, s) => Math.max(m, s.length), 0)
  const keep = Math.min(n, maxPoints)
  const from = n - keep
  const series = all.map((s) => Array.from({ length: keep }, (_, j) => s[from + j] ?? null))
  return { series, points: series.length ? keep : 0, cutSeries, cutPoints: n > maxPoints }
}

export function empty(data: ChartData): boolean {
  return data.points === 0 || data.series.length === 0
}

/** The lowest and highest values drawn, or null with none. */
export function extent(data: ChartData): [number, number] | null {
  let lo = Number.POSITIVE_INFINITY
  let hi = Number.NEGATIVE_INFINITY
  for (const s of data.series)
    for (const v of s) {
      if (v === null) continue
      if (v < lo) lo = v
      if (v > hi) hi = v
    }
  return lo > hi ? null : [lo, hi]
}

/**
 * Chart's y range: `min`/`max` when given, else the data's; bars, and lines and areas with no negative value, from 0.
 * Never empty: an empty one grows by 1 upwards.
 */
export function chartRange(data: ChartData, bars: boolean, min: number | null, max: number | null): [number, number] {
  const [dLo, dHi] = extent(data) ?? [0, 1]
  let lo = min ?? (bars ? Math.min(0, dLo) : dLo >= 0 ? 0 : dLo)
  let hi = max ?? (bars ? Math.max(0, dHi) : dHi)
  if (hi < lo) [lo, hi] = [hi, lo]
  if (hi === lo) hi = lo + 1
  return [lo, hi]
}

/** A sparkline's y range: the data's own (bars from 0), so its shape fills its height; a flat line sits in the middle. */
export function sparkRange(data: ChartData, bars: boolean): [number, number] {
  if (bars) return chartRange(data, true, null, null)
  const [dLo, dHi] = extent(data) ?? [0, 1]
  return dHi === dLo ? [dLo - 1, dHi + 1] : [dLo, dHi]
}

/** Point `i`'s x across `width`: lines and areas from edge to edge, bars at the middle of their slot. */
export function xAt(i: number, n: number, width: number, bars: boolean): number {
  if (bars) return ((i + 0.5) * width) / n
  if (n <= 1) return width / 2
  return (i * width) / (n - 1)
}

/** The point nearest `x` (clamped to the plot). */
export function nearest(x: number, n: number, width: number, bars: boolean): number {
  if (n <= 1 || width <= 0) return 0
  const i = bars ? Math.floor(x / (width / n)) : Math.round(x / (width / (n - 1)))
  return clamp(i, 0, n - 1)
}

/**
 * The points whose x label is drawn: the first, the last, and between them as many as fit `minGap` apart (every k-th
 * point, k the smallest that keeps that distance).
 */
export function xLabels(n: number, width: number, minGap: number, bars: boolean): number[] {
  if (n <= 0) return []
  if (n === 1) return [0]
  const step = xAt(1, n, width, bars) - xAt(0, n, width, bars)
  const k = step <= 0 ? n : Math.max(1, Math.ceil(minGap / step))
  const last = xAt(n - 1, n, width, bars)
  const out = [0]
  for (let i = k; i < n - 1; i += k) if (last - xAt(i, n, width, bars) >= minGap) out.push(i)
  out.push(n - 1)
  return out
}

/** One x-axis label where it is drawn: `left` is its start, in the chart's coordinates. */
export interface PlacedLabel {
  index: number
  text: string
  left: number
  width: number
}

/**
 * The x labels that fit: indices spaced for the widest label, each centred under its point but kept inside the
 * chart, and one that would touch the label before it left out (the last one stays; the one before it goes).
 */
export function placeXLabels(
  labels: readonly (string | null | undefined)[] | null | undefined,
  n: number,
  plotLeft: number,
  plotWidth: number,
  totalWidth: number,
  bars: boolean,
  charWidth: number,
): PlacedLabel[] {
  if (!labels?.length) return []
  let widest = 0
  for (let i = 0; i < n; i++) widest = Math.max(widest, (labels[i]?.length ?? 0) * charWidth)
  const out: PlacedLabel[] = []
  for (const index of xLabels(n, plotWidth, Math.max(48, widest + 12), bars)) {
    const text = labels[index]
    if (!text) continue
    const width = text.length * charWidth
    const cx = plotLeft + xAt(index, n, plotWidth, bars)
    const left = clamp(cx - width / 2, plotLeft, Math.max(plotLeft, totalWidth - width))
    const touches = (p: PlacedLabel | undefined) => !!p && left < p.left + p.width + 6
    if (index === n - 1) while (touches(out[out.length - 1])) out.pop()
    else if (touches(out[out.length - 1])) continue
    out.push({ index, text, left, width })
  }
  return out
}

/** What a screen reader hears: "Chart, 20 points, from 168 to 260 ms". */
export function describe(data: ChartData, unit: string | null, what = 'Chart'): string {
  const range = extent(data)
  if (!range) return `${what}, no data`
  const u = unit?.trim() ? ` ${unit.trim()}` : ''
  return `${what}, ${data.points} ${data.points === 1 ? 'point' : 'points'}, from ${fmt(range[0])} to ${fmt(range[1])}${u}`
}

/** One dashed line of a Chart. */
export interface Threshold {
  value: number
  tone: string
  label: string | null
}

/** `thresholds`: [{value, tone?, label?}]; entries without a numeric value are skipped; tone defaults to muted. */
export function thresholds(raw: Json | undefined): Threshold[] {
  if (!Array.isArray(raw)) return []
  const out: Threshold[] = []
  for (const e of raw) {
    if (!e || typeof e !== 'object' || Array.isArray(e)) continue
    const value = num(e.value)
    if (value === null) continue
    const tone = typeof e.tone === 'string' && TONES.includes(e.tone) ? e.tone : 'muted'
    const label = typeof e.label === 'string' && e.label.trim() ? e.label : null
    out.push({ value, tone, label })
  }
  return out
}

const TONES = catalog.enums.tone ?? []

/** Runs of consecutive non-null points: [from, to] inclusive. */
export function runs(values: (number | null)[]): [number, number][] {
  const out: [number, number][] = []
  let i = 0
  while (i < values.length) {
    if (values[i] === null) {
      i++
      continue
    }
    let j = i
    while (j + 1 < values.length && values[j + 1] !== null) j++
    out.push([i, j])
    i = j + 1
  }
  return out
}

/**
 * The tangents of the monotone cubic through points (X, Y) (Fritsch-Carlson, catalog.json › Chart.curve): the
 * secant slopes, each inner point's mean of the two around it (0 at a peak, a dip or a flat side), each segment's
 * pair set to 0 on a flat segment and scaled back into the circle of radius 3 so the curve never overshoots.
 * The same in data or screen coordinates. X must increase.
 */
export function monotoneTangents(X: readonly number[], Y: readonly number[]): number[] {
  const n = X.length
  if (n < 2) return n ? [0] : []
  const d: number[] = []
  for (let i = 0; i < n - 1; i++) d.push((Y[i + 1] - Y[i]) / (X[i + 1] - X[i]))
  const m = new Array<number>(n)
  m[0] = d[0]
  m[n - 1] = d[n - 2]
  for (let i = 1; i < n - 1; i++) m[i] = d[i - 1] * d[i] <= 0 ? 0 : (d[i - 1] + d[i]) / 2
  for (let i = 0; i < n - 1; i++) {
    if (d[i] === 0) {
      m[i] = 0
      m[i + 1] = 0
      continue
    }
    const a = m[i] / d[i]
    const b = m[i + 1] / d[i]
    const s = a * a + b * b
    if (s > 9) {
      const t = 3 / Math.sqrt(s)
      m[i] = t * a * d[i]
      m[i + 1] = t * b * d[i]
    }
  }
  return m
}

/**
 * An SVG path through points (X, Y), in screen coordinates: straight segments, or with `smooth` the monotone cubic
 * (each segment a Bézier with the control points a third of the way along, on the tangents). One point is a bare
 * move, and two are a straight segment either way.
 */
export function linePath(X: readonly number[], Y: readonly number[], smooth: boolean): string {
  const n = X.length
  if (!n) return ''
  const r = (v: number) => Number(v.toFixed(2))
  let path = `M${r(X[0])} ${r(Y[0])}`
  if (!smooth || n < 3) {
    for (let i = 1; i < n; i++) path += `L${r(X[i])} ${r(Y[i])}`
    return path
  }
  const m = monotoneTangents(X, Y)
  for (let i = 0; i < n - 1; i++) {
    const h = (X[i + 1] - X[i]) / 3
    path += `C${r(X[i] + h)} ${r(Y[i] + m[i] * h)} ${r(X[i + 1] - h)} ${r(Y[i + 1] - m[i + 1] * h)} ${r(X[i + 1])} ${r(Y[i + 1])}`
  }
  return path
}

/** An area's fill at its line: about 52 % of the hue alone, 24 % with other series (catalog.json › Chart.kind). */
export function areaOpacity(series: number): number {
  return series > 1 ? 0.24 : 0.52
}

/** Below this a Stat's backdrop is not drawn (catalog.json › Stat.chart). */
export const BACKDROP_MIN = 24

/** A rect with its corners rounded on one side: the top (a bar going up) or the bottom (going down). */
export function barPath(left: number, top: number, width: number, height: number, radius: number, up: boolean): string {
  const r = Math.max(0, Math.min(radius, width / 2, height))
  const right = left + width
  const bottom = top + height
  const n = (v: number) => Number(v.toFixed(2))
  if (up) {
    return `M${n(left)} ${n(bottom)}V${n(top + r)}Q${n(left)} ${n(top)} ${n(left + r)} ${n(top)}H${n(right - r)}Q${n(right)} ${n(top)} ${n(right)} ${n(top + r)}V${n(bottom)}Z`
  }
  return `M${n(left)} ${n(top)}V${n(bottom - r)}Q${n(left)} ${n(bottom)} ${n(left + r)} ${n(bottom)}H${n(right - r)}Q${n(right)} ${n(bottom)} ${n(right)} ${n(bottom - r)}V${n(top)}Z`
}

// ── Gauge and Meter ──────────────────────────────────────────────────────────

/** `thresholds` of a Gauge: up to two numbers, in the order given. */
export function gaugeThresholds(raw: Json | undefined): number[] {
  if (!Array.isArray(raw)) return []
  return raw.flatMap((x) => (num(x) === null ? [] : [x as number])).slice(0, 2)
}

/** Which colour a gauge's arc takes at `value`: 0 its hue, 1 warning (at or past the first), 2 danger (the second). */
export function gaugeLevel(value: number, marks: number[]): 0 | 1 | 2 {
  if (marks.length >= 2 && value >= marks[1]) return 2
  if (marks.length >= 1 && value >= marks[0]) return 1
  return 0
}

/** The value as a whole percent (72%). */
export function percent(value: number): string {
  return `${Math.round(value * 100)}%`
}

/** The end point of an arc on a circle at (cx, cy) of radius r, at `deg` degrees (0 = east, clockwise on screen). */
export function polar(cx: number, cy: number, r: number, deg: number): [number, number] {
  const a = (deg * Math.PI) / 180
  return [cx + r * Math.cos(a), cy + r * Math.sin(a)]
}

/** An SVG arc path from `from` to `to` degrees (clockwise on screen, at most 360). */
export function arcPath(cx: number, cy: number, r: number, from: number, to: number): string {
  const sweep = Math.min(359.99, Math.max(0, to - from))
  const [x0, y0] = polar(cx, cy, r, from)
  const [x1, y1] = polar(cx, cy, r, from + sweep)
  const n = (v: number) => Number(v.toFixed(3))
  return `M${n(x0)} ${n(y0)}A${n(r)} ${n(r)} 0 ${sweep > 180 ? 1 : 0} 1 ${n(x1)} ${n(y1)}`
}

/** A meter's segments: their values (negative or not numbers as 0), the first `max` of them. */
export function meterValues(raw: Json | undefined, max: number): number[] {
  if (!Array.isArray(raw)) return []
  return raw.slice(0, max).map((x) => Math.max(0, num(x) ?? 0))
}

/**
 * Where each segment ends along the bar, as fractions of `max` (or of the sum when `max` is null or not more than 0),
 * clamped at 1; the track is what is left.
 */
export function meterEnds(values: number[], max: number | null): number[] {
  const total = max !== null && max > 0 ? max : values.reduce((a, b) => a + b, 0)
  if (total <= 0) return values.map(() => 0)
  let acc = 0
  return values.map((v) => {
    acc += v
    return Math.min(1, acc / total)
  })
}

// ── Steps ────────────────────────────────────────────────────────────────────

export type StepState = 'pending' | 'active' | 'done' | 'blocked' | 'failed' | 'skipped'

const STEP_STATES: readonly string[] = catalog.enums.stepState ?? [
  'pending',
  'active',
  'done',
  'blocked',
  'failed',
  'skipped',
]

export interface Step {
  title: string
  detail: string | null
  state: StepState
  progress: number | null
}

/**
 * `items`: each an object with a `title`; `state` a `stepState` name (pending when missing or unknown), `progress`
 * 0..1 (clamped). Entries that aren't objects are skipped; the first `max` are kept.
 */
export function stepItems(raw: Json | undefined, max: number): Step[] {
  if (!Array.isArray(raw)) return []
  const out: Step[] = []
  for (const e of raw.slice(0, max)) {
    if (!e || typeof e !== 'object' || Array.isArray(e)) continue
    const state = typeof e.state === 'string' && STEP_STATES.includes(e.state) ? (e.state as StepState) : 'pending'
    const progress = num(e.progress)
    out.push({
      title: typeof e.title === 'string' ? e.title : '',
      detail: typeof e.detail === 'string' && e.detail.trim() ? e.detail : null,
      state,
      progress: progress === null ? null : clamp(progress, 0, 1),
    })
  }
  return out
}

/** The line between step `i` and the next is done (success) only between two done steps. */
export function doneLink(steps: Step[], i: number): boolean {
  return steps[i]?.state === 'done' && steps[i + 1]?.state === 'done'
}

/** The step a horizontal row keeps in view: the first active one, else the last done one, else the first. */
export function focusStep(steps: Step[]): number {
  const active = steps.findIndex((s) => s.state === 'active')
  if (active >= 0) return active
  for (let i = steps.length - 1; i >= 0; i--) if (steps[i].state === 'done') return i
  return 0
}

/** A pending or skipped step's title is muted. */
export function quietStep(state: StepState): boolean {
  return state === 'pending' || state === 'skipped'
}

export function stepStateName(state: StepState): string {
  return state === 'active' ? 'in progress' : state
}

// ── Waveform ─────────────────────────────────────────────────────────────────

export const WAVE_BAR = 2
export const WAVE_GAP = 1.5

/** `peaks`: numbers 0..1 (clamped; anything else 0), the first `max`. */
export function wavePeaks(raw: Json | undefined, max: number): number[] {
  if (!Array.isArray(raw)) return []
  return raw.slice(0, max).map((x) => clamp(num(x) ?? 0, 0, 1))
}

/** How many bars of `bar` with `gap` between them fit in `width`. */
export function waveBars(width: number, bar = WAVE_BAR, gap = WAVE_GAP): number {
  return width < bar ? 0 : Math.floor((width + gap) / (bar + gap))
}

/** `peaks` as `count` bars: each the maximum of its bucket; with fewer peaks than bars, each the peak under it. */
export function resample(peaks: number[], count: number): number[] {
  const n = peaks.length
  if (count <= 0) return []
  if (n === 0) return new Array(count).fill(0)
  return Array.from({ length: count }, (_, i) => {
    const from = Math.floor((i * n) / count)
    const to = Math.min(n, Math.max(from + 1, Math.floor(((i + 1) * n) / count)))
    let m = 0
    for (let k = from; k < to; k++) if (peaks[k] > m) m = peaks[k]
    return m
  })
}

/** `markers`: fractions 0..1 (clamped), numbers only. */
export function waveMarkers(raw: Json | undefined, max: number): number[] {
  if (!Array.isArray(raw)) return []
  return raw.slice(0, max).flatMap((x) => {
    const v = num(x)
    return v === null ? [] : [clamp(v, 0, 1)]
  })
}
