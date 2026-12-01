// The Logs page's logic, apart from its rendering: what a filter asks iii cloud for, which pushed lines it keeps,
// how lines are written down in the person's time, and what one trace's lines say about its workers.

import type { LogLine } from './follow'
import { ANSI } from './model'
import { LOG_LEVELS, type LogsFilter } from './route'

const HOUR = 3_600_000
export const PERIOD_MS = { '1h': HOUR, '24h': 24 * HOUR, '3d': 72 * HOUR, '7d': 168 * HOUR } as const

/** iii cloud's lines are kept 7 days: a period that has no `since` of its own asks for them all. */
export type Window = { since?: string; until?: string }

/**
 * The window a filter reads, at `now`. A trace asks for no window; `live` is since the serving deployment went live
 * (`servingSince`), and 7 days is the longest iii cloud keeps, so it asks for none.
 */
export function windowOf(f: LogsFilter, now: number, servingSince: string | null): Window {
  if (f.since || f.until) return { since: f.since, until: f.until }
  if (f.trace) return {}
  const period = f.period ?? (f.deploy ? '7d' : '3d')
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
