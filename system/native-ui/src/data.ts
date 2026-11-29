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

export interface Sample {
  at: number
  values: Record<string, number>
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
  cpu: { model: string; threads: number; usage: number | null; mhz: number | null; load: number[] }
  memory: { total: number; used: number; available: number; swap_total: number; swap_used: number }
  temps: { id: string; label: string; c: number }[]
  gpus: {
    id: string
    name: string
    busy: number | null
    vram_used: number | null
    vram_total: number | null
    c: number | null
  }[]
  disks: { id: string; read_bps: number | null; write_bps: number | null; busy: number | null }[]
  volumes: { mount: string; fs: string; total: number; used: number; available: number }[]
  net: { id: string; rx_bps: number | null; tx_bps: number | null }[]
  net_virtual: string[]
}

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

/** A percent with no decimals, or an en dash. */
export const pct = (v: number | null | undefined) => (typeof v === 'number' ? String(Math.round(v)) : '–')
