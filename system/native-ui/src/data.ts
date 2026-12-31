/**
 * What the system worker answers, and the pure helpers the page draws it
 * with: windows, rolling a history forward with each sample, labels and
 * numbers for people. Everything here is computed in the script: the host
 * formats nothing.
 */

export type WindowName = '1m' | '15m' | '1h' | '24h'

export const WINDOWS: readonly { name: WindowName; label: string }[] = [
  { name: '1m', label: '1 min' },
  { name: '15m', label: '15 min' },
  { name: '1h', label: '1 h' },
  { name: '24h', label: '24 h' },
]

export interface Volume {
  mount: string
  fs: string
  total: number
  used: number
  available: number
  /** How full it is, judged by the worker: a warning from 90 %, critical from 98 %. */
  level?: 'ok' | 'warning' | 'critical'
}

export interface Sample {
  at: number
  values: Record<string, number>
  volumes?: Volume[]
}

export interface History {
  window: WindowName
  step_s: number
  end_at: number
  series: Record<string, (number | null)[]>
}

export interface Snapshot {
  at: number
  host: { name: string; os: string; kernel: string; arch: string; uptime_s: number; virtual?: string }
  cpu: {
    model: string
    threads: number
    usage: number | null
    mhz: number | null
    load: number[]
    /** Each logical CPU's busy %, in order (`cpu:<n>` in samples). */
    cores?: number[]
  }
  memory: { total: number; used: number; available: number; swap_total: number; swap_used: number }
  /** Every sensor; `max` is the sensor's own limit, when it states one. */
  temps: Temp[]
  gpus: {
    id: string
    name: string
    busy: number | null
    vram_used: number | null
    vram_total: number | null
    c: number | null
  }[]
  disks: { id: string; read_bps: number | null; write_bps: number | null; busy: number | null }[]
  volumes: Volume[]
  net: { id: string; rx_bps: number | null; tx_bps: number | null }[]
  net_virtual: string[]
  fans?: { id: string; label: string; rpm: number | null }[]
  /** Watts now: `gpu:<id>` for each GPU, `cpu` when the worker may read it. */
  power?: { id: string; label: string; w: number | null }[]
  /** Linux PSI: % of the time some task stalled on each, over the last minute. */
  pressure?: { cpu: number | null; mem: number | null; io: number | null } | null
  battery?: Battery | null
  ssd?: Ssd[]
}

export interface Temp {
  id: string
  label: string
  c: number | null
  max?: number | null
}

export interface Battery {
  pct: number | null
  state: 'charging' | 'discharging' | 'full' | 'unknown'
  time_s: number | null
  health_pct: number | null
  cycles: number | null
}

/** An NVMe drive's health, or why the worker could not read it. */
export type Ssd =
  | {
      id: string
      model: string
      wear_pct: number | null
      written_bytes: number | null
      errors: number | null
      power_on_h: number | null
      c: number | null
      error?: undefined
    }
  | { id: string; model: string; error: 'permission' | 'unsupported' }

export type Points = (number | null)[]

/** The series the page asks for: the CPU chart's and the tiles'. */
export const KEYS = ['cpu', 'gpu', 'ram', 'temp', 'disk.read', 'disk.write', 'net.rx', 'net.tx'] as const

/**
 * `history` moved forward by one sample: a sample in the newest slot
 * updates it as a running mean (`open` samples so far), one in a later slot
 * appends (with gaps for the slots skipped) and drops as many from the
 * front. Returns the new history and the new count; an older sample changes
 * nothing.
 */
export function roll(history: History, sample: Sample, open: number): { history: History; open: number } {
  const step = history.step_s * 1000
  const end = Math.floor(history.end_at / step)
  const slot = Math.floor(sample.at / step)
  if (slot < end) return { history, open }
  const series: Record<string, (number | null)[]> = {}
  if (slot === end) {
    for (const [key, points] of Object.entries(history.series)) {
      const v = sample.values[key]
      const copy = points.slice()
      const last = copy[copy.length - 1]
      if (typeof v === 'number') {
        copy[copy.length - 1] = last === null || last === undefined ? v : (last * open + v) / (open + 1)
      }
      series[key] = copy
    }
    return { history: { ...history, series }, open: open + 1 }
  }
  const shift = slot - end
  for (const [key, points] of Object.entries(history.series)) {
    const v = sample.values[key]
    const added: (number | null)[] = []
    for (let i = 1; i < Math.min(shift, points.length + 1); i++) added.push(null)
    added.push(typeof v === 'number' ? v : null)
    series[key] = points.concat(added).slice(-points.length)
  }
  return { history: { ...history, end_at: slot * step, series }, open: 1 }
}

/** The sum of two series point by point (null where both are). */
export function sum(a: readonly (number | null)[] = [], b: readonly (number | null)[] = []): (number | null)[] {
  const n = Math.max(a.length, b.length)
  const out: (number | null)[] = []
  for (let i = 0; i < n; i++) {
    const x = a[i] ?? null
    const y = b[i] ?? null
    out.push(x === null && y === null ? null : (x ?? 0) + (y ?? 0))
  }
  return out
}

/** The newest number of a series, or null. */
export function latest(points: readonly (number | null)[] | undefined): number | null {
  if (!points) return null
  for (let i = points.length - 1; i >= 0; i--) {
    const v = points[i]
    if (typeof v === 'number') return v
  }
  return null
}

const pad = (n: number) => String(n).padStart(2, '0')

/** One x label per point: HH:MM:SS for the minute, HH:MM otherwise. */
export function labels(history: History): string[] {
  const n = history.series.cpu?.length ?? 0
  const step = history.step_s * 1000
  const out: string[] = []
  for (let i = 0; i < n; i++) {
    const d = new Date(history.end_at - (n - 1 - i) * step)
    const hm = `${pad(d.getHours())}:${pad(d.getMinutes())}`
    out.push(history.step_s < 60 ? `${hm}:${pad(d.getSeconds())}` : hm)
  }
  return out
}

const UNITS = ['B', 'kB', 'MB', 'GB', 'TB', 'PB']

/** `[number, unit]` in decimal units: `[1.2, 'TB']`, `[512, 'MB']`. */
export function bytes(n: number): [string, string] {
  let v = Math.max(0, n)
  let u = 0
  while (v >= 1000 && u < UNITS.length - 1) {
    v /= 1000
    u++
  }
  const text = u === 0 || v >= 10 ? String(Math.round(v)) : v.toFixed(1)
  return [text, UNITS[u]]
}

export const bytesText = (n: number) => bytes(n).join(' ')

/** A rate: `[1.2, 'MB/s']`. */
export function rate(n: number): [string, string] {
  const [v, u] = bytes(n)
  return [v, `${u}/s`]
}

export const rateText = (n: number) => rate(n).join(' ')

/** `3 d 4 h`, `5 h 12 min`, `7 min`. */
export function uptime(s: number): string {
  const d = Math.floor(s / 86_400)
  const h = Math.floor((s % 86_400) / 3_600)
  const m = Math.floor((s % 3_600) / 60)
  if (d > 0) return `${d} d ${h} h`
  if (h > 0) return `${h} h ${m} min`
  return `${m} min`
}

/** A small percent with one decimal (`0.5`), a larger one with none (`12`), or an en dash. */
export const pct1 = (v: number | null | undefined) =>
  typeof v === 'number' ? (Math.abs(v) < 10 ? v.toFixed(1) : String(Math.round(v))) : '–'

/** A percent with no decimals, or an en dash. */
export const pct = (v: number | null | undefined) => (typeof v === 'number' ? String(Math.round(v)) : '–')

/** A finite number, or null: worker data is checked field by field. */
export const num = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) ? v : null)

/** The mean, the highest point and its index over a series' numbers (null when it has none). */
export function summary(points: readonly (number | null)[] | undefined): {
  avg: number | null
  peak: number | null
  at: number
} {
  let total = 0
  let count = 0
  let peak: number | null = null
  let at = -1
  for (let i = 0; i < (points?.length ?? 0); i++) {
    const v = (points as Points)[i]
    if (typeof v !== 'number') continue
    total += v
    count++
    if (peak === null || v >= peak) {
      peak = v
      at = i
    }
  }
  return { avg: count ? total / count : null, peak, at }
}

/** How many points are at or above `limit`. */
export function over(points: readonly (number | null)[] | undefined, limit: number): number {
  let n = 0
  for (const v of points ?? []) if (typeof v === 'number' && v >= limit) n++
  return n
}

/**
 * How many of the newest points in a row are at or above `limit` (a gap
 * in the newest slot, not filled yet, is skipped; any other gap ends it).
 */
export function trailing(points: readonly (number | null)[] | undefined, limit: number): number {
  const p = points ?? []
  let i = p.length - 1
  if (i >= 0 && p[i] === null) i--
  let n = 0
  for (; i >= 0; i--) {
    const v = p[i]
    if (typeof v !== 'number' || v < limit) break
    n++
  }
  return n
}

/** The time of point `i` of `history` (each point is its slot's start). */
export function pointTime(history: History, i: number, n: number): number {
  return history.end_at - (n - 1 - i) * history.step_s * 1000
}

/** `07:41`, in the VM's time zone (as the page's labels). */
export function clock(ms: number): string {
  const d = new Date(ms)
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`
}

/** `1 minute`, `6 minutes`, `1 h 20 min`: a stretch of time in words. */
export function minutes(s: number): string {
  const m = Math.max(1, Math.floor(s / 60))
  if (m < 60) return m === 1 ? '1 minute' : `${m} minutes`
  return uptime(m * 60)
}

/** `40 s`, `6 min`, `1 h 20 min`: a short stretch of time. */
export function span(s: number): string {
  if (s < 60) return `${Math.round(s)} s`
  return s < 3_600 ? `${Math.floor(s / 60)} min` : uptime(s)
}

/** Lists compared item by item, for memos of keys (a new array with the same keys changes nothing). */
export const sameList = {
  equals: (a: readonly unknown[], b: readonly unknown[]) => a.length === b.length && a.every((x, i) => x === b[i]),
}

/** An x label for a point `s` seconds before the newest: `now`, `−30 s`, `−5 min`, `−2 h`. */
export function ago(s: number): string {
  if (s <= 0) return 'now'
  if (s < 60) return `−${Math.round(s)} s`
  if (s < 3_600) return `−${Math.round(s / 60)} min`
  return `−${Math.round(s / 3_600)} h`
}

/** One relative label per point of `history` (`n` points). */
export function agoLabels(history: History, n: number): string[] {
  return Array.from({ length: n }, (_, i) => ago((n - 1 - i) * history.step_s))
}

/** `[61, '°C']`. */
export const celsius = (n: number | null): [string, string] => [pct(n), '°C']

/** `[84, 'W']`, `[6.5, 'W']`. */
export const watts = (n: number | null): [string, string] => [
  n === null ? '–' : n < 10 ? n.toFixed(1) : String(Math.round(n)),
  'W',
]

/** A value and its unit as one text: `31%`, `61 °C`, `1.2 MB/s`, `2.08`. */
export function joined([value, unit]: [string, string]): string {
  if (!unit) return value
  return unit === '%' ? `${value}%` : `${value} ${unit}`
}

/** A load in a hue: blue, amber from `warn`, rose from `danger`. */
export function heat(n: number | null, warn: number, danger: number): 'blue' | 'amber' | 'rose' {
  if (n === null) return 'blue'
  return n >= danger ? 'rose' : n >= warn ? 'amber' : 'blue'
}

/** A temperature's limits: its sensor's own `max` (warning 15 °C under it, danger 5 °C under), else 80 and 90 °C. */
export function tempLimits(max: number | null | undefined): { warn: number; danger: number; top: number } {
  return typeof max === 'number' && max > 20
    ? { warn: max - 15, danger: max - 5, top: max }
    : { warn: 80, danger: 90, top: 100 }
}

/** The message of a failed call. */
export const why = (e: unknown) => (e as { message?: string } | null)?.message ?? String(e)

/** The round number at or above `x` an axis can show: 1, 1.5, 2, 2.5, 3, 4, 5, 6, 8 × 10ⁿ. */
export function niceCeil(x: number): number {
  if (!(x > 0)) return 1
  const e = 10 ** Math.floor(Math.log10(x))
  for (const m of [1, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10]) if (x <= m * e * (1 + 1e-9)) return m * e
  return 10 * e
}
