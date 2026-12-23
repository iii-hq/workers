// The Logs page's logic, apart from its rendering: what a filter asks iii cloud for, which pushed lines it keeps,
// how lines are written down in the person's time, and what one trace's lines say about its workers.

import type { LogLine } from './follow'
import { ANSI } from './model'
import { LOG_LEVELS, LOG_SOURCES, type LogsFilter } from './route'
import type { LogHistogram } from './types'

const HOUR = 3_600_000
export const PERIOD_MS = { '1h': HOUR, '24h': 24 * HOUR, '3d': 72 * HOUR, '7d': 168 * HOUR } as const
/** What each period is called, in the same order. */
export const PERIOD_WORDS: Record<keyof typeof PERIOD_MS, string> = {
  '1h': 'Last hour',
  '24h': 'Last 24 hours',
  '3d': 'Last 3 days',
  '7d': 'Last 7 days',
}

/** iii cloud's lines are kept 7 days: a period that has no `since` of its own asks for them all. */
export type Window = { since?: string; until?: string }

/**
 * The window a filter reads, at `now`. A trace asks for no window; `live` is since the serving deployment went live
 * (`servingSince`), and 7 days is the longest iii cloud keeps, so it asks for none.
 */
export function windowOf(f: LogsFilter, now: number, servingSince: string | null): Window {
  if (f.since || f.until) return { since: f.since, until: f.until }
  if (f.trace) return {}
  const period = f.period ?? '7d'
  if (period === 'live') return servingSince ? { since: servingSince } : {}
  if (period === '7d') return {}
  return { since: new Date(now - PERIOD_MS[period]).toISOString() }
}

/** `?level=warn&since=…`: the filter in iii cloud's words (the histogram takes the same). */
export function logsQuery(f: LogsFilter, w: Window, cursor?: string | null): string {
  const q = new URLSearchParams()
  for (const [k, v] of [
    ['level', f.level],
    ['source', f.source],
    ['worker', f.worker],
    ['deployment_id', f.deploy],
    ['trace_id', f.trace],
    ['q', f.q],
    ['since', w.since],
    ['until', w.until],
    ['cursor', cursor],
  ] as const)
    if (v) q.set(k, v)
  const s = q.toString()
  return s ? `?${s}` : ''
}

const rank = (level: string | undefined) => LOG_LEVELS.indexOf((level ?? 'info') as (typeof LOG_LEVELS)[number])

/** Whether a pushed line passes the filter the page is on (iii cloud's tail only filters by worker). */
export function keeps(l: LogLine, f: LogsFilter, w: Window): boolean {
  if (f.level && rank(l.level) < rank(f.level)) return false
  if (f.source && l.source !== f.source) return false
  if (f.worker && l.worker !== f.worker) return false
  if (f.deploy && l.deployment_id !== f.deploy) return false
  if (f.trace && l.trace_id !== f.trace) return false
  if (f.q && !l.message.toLowerCase().includes(f.q.toLowerCase())) return false
  // A window that ends is a stretch of the past: nothing pushed belongs in it.
  if (w.until) return false
  return !(w.since && l.time && l.time < w.since)
}

/** What makes a line the same line when a page and the stream both carry it. */
export const lineKey = (l: LogLine) =>
  [l.time, l.deployment_id, l.worker, l.group, l.span_id, l.level, l.message].join('\u0000')

/**
 * What a row says of a line: the text of a JSON log line (`{"fields":{"message":…}}`, the engine's), or a tracing
 * logger's line without its `<timestamp> LEVEL target: ` (or the http worker's `[time] [LEVEL] target `). The opened line says all of it.
 */
export function plain(raw: string): string {
  const message = raw.replace(ANSI, '')
  if (message.startsWith('{')) {
    try {
      const j = JSON.parse(message) as { fields?: { message?: unknown }; message?: unknown }
      const m = j.fields?.message ?? j.message
      if (typeof m === 'string' && m) return m
    } catch {
      // not JSON after all: the line as it is
    }
  }
  return message
    .replace(/^\S+Z\s+(?:TRACE|DEBUG|INFO|WARN|ERROR)\s+[\w:]+:\s+/, '')
    .replace(/^\[[^\]]+\]\s+\[(?:TRACE|DEBUG|INFO|WARN|WARNING|ERROR)\]\s+[\w:]+\s+/, '')
}

// ---- time, in the person's own ----

const part = (p: Intl.DateTimeFormatPart[], t: string) => p.find((x) => x.type === t)?.value ?? ''
const fmt = (iso: string, ms: boolean) =>
  new Intl.DateTimeFormat('en-GB', {
    day: 'numeric',
    month: 'short',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    ...(ms ? { fractionalSecondDigits: 3 as const } : {}),
    hourCycle: 'h23',
  }).formatToParts(new Date(iso))

/** `27 Nov`. */
export const dayOf = (iso: string) => {
  const p = fmt(iso, false)
  return `${part(p, 'day')} ${part(p, 'month')}`
}
/** `07:59:30`, or `07:59:30.643` with `ms`. */
export const timeOf = (iso: string, ms = false) => {
  const p = fmt(iso, ms)
  return `${part(p, 'hour')}:${part(p, 'minute')}:${part(p, 'second')}${ms ? `.${part(p, 'fractionalSecond')}` : ''}`
}
/** `27 Nov 07:59:30`, or with milliseconds. */
export const stamp = (iso: string, ms = false) => `${dayOf(iso)} ${timeOf(iso, ms)}`
/** `10:56:51 UTC`. */
export const utcOf = (iso: string) => `${new Date(iso).toISOString().slice(11, 19)} UTC`

/** `UTC−3`, `UTC+5:30`, `UTC`: the person's offset at `at`. */
export function zoneName(at = new Date()): string {
  const m = -at.getTimezoneOffset()
  if (!m) return 'UTC'
  const a = Math.abs(m)
  return `UTC${m < 0 ? '−' : '+'}${Math.floor(a / 60)}${a % 60 ? `:${String(a % 60).padStart(2, '0')}` : ''}`
}

/** `+0 ms`, `+12 ms`, `+1.98 s`, `+2 min 3 s`. */
export function offsetOf(ms: number): string {
  if (ms < 1000) return `+${Math.round(ms)} ms`
  if (ms < 60_000) return `+${(ms / 1000).toFixed(2).replace(/\.?0+$/, '')} s`
  return `+${Math.floor(ms / 60_000)} min ${Math.round((ms % 60_000) / 1000)} s`
}
export const spanOf = (ms: number) => offsetOf(ms).slice(1)

// ---- a trace, from its lines alone ----

export type Lane = { name: string; lines: number; from: number; to: number }

/** Each worker's first and last line of the trace, relative to the trace's first line, earliest first. */
export function lanesOf(lines: LogLine[]): { lanes: Lane[]; start: number; end: number } {
  const stamped = lines.filter((l) => l.time).map((l) => ({ l, t: Date.parse(l.time as string) }))
  if (!stamped.length) return { lanes: [], start: 0, end: 0 }
  const start = Math.min(...stamped.map((x) => x.t))
  const end = Math.max(...stamped.map((x) => x.t))
  const by = new Map<string, Lane>()
  for (const { l, t } of stamped) {
    const name = l.worker ?? l.source ?? 'unknown'
    const lane = by.get(name)
    if (lane) {
      lane.lines += 1
      lane.from = Math.min(lane.from, t - start)
      lane.to = Math.max(lane.to, t - start)
    } else by.set(name, { name, lines: 1, from: t - start, to: t - start })
  }
  return { lanes: [...by.values()].sort((a, b) => a.from - b.from), start, end }
}

/** Round ticks along `span` ms: 0, 0.5 s, 1 s… */
export function ticksOf(span: number): number[] {
  if (span <= 0) return [0]
  const raw = span / 4
  const mag = 10 ** Math.floor(Math.log10(raw))
  const step = ([1, 2, 5, 10].find((m) => m * mag >= raw) ?? 10) * mag
  const out: number[] = []
  for (let t = 0; t <= span; t += step) out.push(t)
  return out
}
export const tickWords = (ms: number) => (ms === 0 ? '0' : ms < 1000 ? `${ms} ms` : `${+(ms / 1000).toFixed(2)} s`)

// ---- the chart: what its bars say ----

export type Bucket = LogHistogram['buckets'][number]
export const sum = (b: Bucket[], k: 'error' | 'warn' | 'info' | 'debug') => b.reduce((n, x) => n + (x[k] ?? 0), 0)
/** The bucket's size in words; iii cloud picks it to fit about 24 buckets, so it is rarely round. */
export const stepWords = (s: number) =>
  s >= 5400 ? `${Math.round(s / 3600)} hours` : s >= 2700 ? 'hour' : s >= 90 ? `${Math.round(s / 60)} min` : `${s} s`
/** `07:55` when the seconds are zero, else `07:55:51`. */
export const brief = (iso: string) => timeOf(iso).replace(/:00$/, '')

/** The bar a pointer at `x` is over, of `count` bars spread across `width` from `left`. */
export const barAt = (x: number, left: number, width: number, count: number) =>
  width > 0 && count > 0 ? Math.max(0, Math.min(count - 1, Math.floor(((x - left) / width) * count))) : 0

/**
 * The window bars `a` to `b` read (either order): from the first one's start to the last one's end, which never
 * passes `now` (the last bucket ends after it). A bar alone reads its own span. Null when nothing is left to read.
 */
export function barsWindow(
  starts: string[],
  stepMs: number,
  a: number,
  b: number,
  now: number,
): { since: string; until: string } | null {
  const [lo, hi] = a <= b ? [a, b] : [b, a]
  if (!starts[lo] || !starts[hi]) return null
  const from = Date.parse(starts[lo])
  const to = Math.min(Date.parse(starts[hi]) + stepMs, now)
  return to > from ? { since: new Date(from).toISOString(), until: new Date(to).toISOString() } : null
}

/** `27 Nov 07:00 – 08:00`: a window in words (an end it does not have is `Before` or `now`). */
export const rangeWords = (since?: string, until?: string) =>
  `${since ? `${dayOf(since)} ${brief(since)}` : 'Before'} – ${until ? (!since || dayOf(until) !== dayOf(since) ? `${dayOf(until)} ` : '') + brief(until) : 'now'}`

/** `Last 7 days`, `Since #30 went live`, or the window's own span: the chart's title. */
export function periodWords(f: LogsFilter, period: string, serving: number | null): string {
  if (f.since || f.until) return rangeWords(f.since, f.until)
  if (period === 'live') return serving ? `Since #${serving} went live` : 'Since it went live'
  return PERIOD_WORDS[period as keyof typeof PERIOD_WORDS] ?? PERIOD_WORDS['7d']
}

const MINUTE = 60_000
const DAY = 24 * HOUR
const TICK_STEPS = [MINUTE, 5 * MINUTE, 15 * MINUTE, 30 * MINUTE, HOUR, 3 * HOUR, 6 * HOUR, 12 * HOUR, DAY, 2 * DAY]

/**
 * The labels under the bars: the smallest round step (1 min to 2 days) that gives at most `max`, at the person's own
 * clock (a day's start reads as the day, the others as the time). `at` is where it falls, in milliseconds.
 */
export function axisTicks(from: number, to: number, max = 7): { at: number; label: string }[] {
  const midnight = (t: number) => {
    const d = new Date(t)
    d.setHours(0, 0, 0, 0)
    return d.getTime()
  }
  const marks = (step: number) => {
    const out: number[] = []
    const days = Math.max(1, Math.round(step / DAY))
    for (let n = 0, day = new Date(midnight(from)); day.getTime() < to; n++, day.setDate(day.getDate() + 1)) {
      const [y, m, d] = [day.getFullYear(), day.getMonth(), day.getDate()]
      // Seconds past local midnight: the constructor reads them as wall-clock time.
      for (let off = 0; off < DAY && (step < DAY || (n % days === 0 && off === 0)); off += Math.min(step, DAY)) {
        const t = new Date(y, m, d, 0, 0, off / 1000).getTime()
        if (t > from && t < to) out.push(t)
      }
    }
    return out
  }
  let step = 2 * DAY
  let at: number[] = []
  for (const s of TICK_STEPS.filter((x) => x >= (to - from) / (max + 1))) {
    step = s
    at = marks(s)
    if (at.length <= max) break
  }
  return at.map((t) => ({
    at: t,
    label: step >= DAY || t === midnight(t) ? dayOf(new Date(t).toISOString()) : brief(new Date(t).toISOString()),
  }))
}

// ---- the query bar ----

/** `12.4K`: a count that fits a chip. */
export const compact = (n: number) =>
  new Intl.NumberFormat('en', { notation: 'compact', maximumFractionDigits: 1 }).format(n)

/**
 * What a typed `key:value` word says as a filter, or null when it is not one (text stays text). `deployId` turns
 * `#29` or `29` into the deployment's id; a word that names none is not a token.
 */
export function parseToken(word: string, deployId: (v: string) => string | undefined): Partial<LogsFilter> | null {
  const m = /^(level|source|worker|deploy|deployment|trace):(.+)$/i.exec(word)
  if (!m) return null
  const key = m[1].toLowerCase()
  const v = m[2]
  const lower = v.toLowerCase()
  if (key === 'level') return (LOG_LEVELS as readonly string[]).includes(lower) ? { level: lower as never } : null
  if (key === 'source') return (LOG_SOURCES as readonly string[]).includes(lower) ? { source: lower as never } : null
  if (key === 'worker') return { worker: v }
  if (key === 'trace') return { trace: v }
  const id = deployId(v)
  return id ? { deploy: id } : null
}

/** A minute of lines around one: the window "Around this line" reads. */
export const aroundWindow = (iso: string, ms = 30_000) => ({
  since: new Date(Date.parse(iso) - ms).toISOString(),
  until: new Date(Date.parse(iso) + ms).toISOString(),
})

/** The lines as a text file: time, level, who wrote it, the message. */
export const linesText = (lines: LogLine[]) =>
  `${lines.map((l) => [l.time ?? '', l.level ?? '', l.worker ?? l.source ?? '', plain(l.message)].join(' ')).join('\n')}\n`
