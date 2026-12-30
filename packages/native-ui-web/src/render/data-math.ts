/**
 * The data types' pure parts (catalogue 3, projects/native-ui-catalog-3 design.md): series, ranges, x positions,
 * thresholds, gauge levels, meter ends, steps and waveform resampling. The same rules as the Android host's
 * ChartMath, GaugeMath, StepsMath and WaveMath, so the three hosts draw the same picture from the same props.
 */

import { catalog, type Json } from '../host/catalog'
import { clamp, num, type Step, type StepState, type Threshold } from './data-pure'

export * from './data-pure'

// ── Numbers, hues, limits ────────────────────────────────────────────────────

/** A list of numbers with gaps: each entry a number, or null (a null, or anything that isn't a number). */
export function numbers(v: Json | undefined): (number | null)[] | null {
  return Array.isArray(v) ? v.map((x) => num(x)) : null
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

// ── Thresholds ───────────────────────────────────────────────────────────────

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

// ── Gauge and Meter ──────────────────────────────────────────────────────────

/** `thresholds` of a Gauge: up to two numbers, in the order given. */
export function gaugeThresholds(raw: Json | undefined): number[] {
  if (!Array.isArray(raw)) return []
  return raw.flatMap((x) => (num(x) === null ? [] : [x as number])).slice(0, 2)
}

// ── Steps ────────────────────────────────────────────────────────────────────

const STEP_STATES: readonly string[] = catalog.enums.stepState ?? [
  'pending',
  'active',
  'done',
  'blocked',
  'failed',
  'skipped',
]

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
