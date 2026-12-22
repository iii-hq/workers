/**
 * Schedules (review 2.4), read from the cron worker: when each one fires in words, its day as a lane, how its
 * last run went and who owns it. Times are the person's own clock (the browser's).
 */

import type { CountWord } from './first'

// --- what cron answers (`cron::schedules::*`, `cron::runs::list`) ----------------------------------

export type RunStatus = 'running' | 'ok' | 'failed' | 'blocked' | 'interrupted' | 'skipped' | 'missed' | 'sent'

export interface CronRun {
  id: string
  status: RunStatus
  scheduled_at?: number
  started_at?: number
  took_ms?: number
  error?: string
  session_id?: string
  count?: number
}

export type Description =
  | { kind: 'every'; every_ms: number; phase_ms: number }
  | { kind: 'daily'; times: string[]; timezone: string }
  | { kind: 'weekdays'; times: string[]; timezone: string }
  | { kind: 'weekly'; days: string[]; times: string[]; timezone: string }
  | { kind: 'once'; at: number }
  | { kind: 'custom' }

export interface AgentTarget {
  prompt?: string
  session_id?: string
  /** Its own chat; not to be sent back. */
  chat?: string
  profile?: string
  model?: string
  folder?: string
}

export type Target = { agent: AgentTarget } | { function_id: string; namespace?: string; input?: unknown }

export interface ScheduleRow {
  /** The `external_id` of its activity. */
  id: string
  origin: 'saved' | 'code' | 'chat'
  name?: string
  owner: { kind: 'worker' | 'chat' | 'person' | 'agent'; name?: string; session_id?: string }
  target?: Target
  expression: string
  timezone: string
  description: Description
  per_day: number
  enabled: boolean
  next_at?: number
  since: number
  fires: number
  failed: number
  broken?: string
  redacted?: boolean
  /** A worker's own housekeeping. */
  internal?: boolean
  revision?: number
  last?: CronRun
  running?: number
}

export interface ScheduleFires {
  id: string
  fires?: number[]
  band?: { every_ms: number; count: number; spans: { from: number; to: number }[] }
  runs?: { id: string; at: number; status: RunStatus; count?: number; until?: number }[]
  known_from?: number
}

export interface Schedules {
  rows: ScheduleRow[]
  fires: Map<string, ScheduleFires>
  day: Day
  at: number
}

// --- the person's clock ------------------------------------------------------------------------------

const MINUTE = 60_000
const HOUR = 60 * MINUTE
const DAY = 24 * HOUR

export interface Day {
  from: number
  to: number
}

/** The day `at` falls on, midnight to midnight. A day of a clock change is not 24 h long. */
export function dayOf(at: number, plus = 0): Day {
  const d = new Date(at)
  return { from: new Date(d.getFullYear(), d.getMonth(), d.getDate() + plus).getTime(), to: new Date(d.getFullYear(), d.getMonth(), d.getDate() + plus + 1).getTime() }
}

const two = (n: number) => String(n).padStart(2, '0')
export const clockOf = (at: number): string => `${two(new Date(at).getHours())}:${two(new Date(at).getMinutes())}`
const WEEKDAY = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat']
const MONTH = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']
export const weekdayOf = (at: number): string => WEEKDAY[new Date(at).getDay()] ?? ''

/** "Today, 06:00", "Tomorrow, 06:00", "Yesterday, 06:00", "Mon, 18:00" within the week, "4 Jan, 18:00". */
export function whenOf(at: number, now: number): string {
  const days = Math.round((dayOf(at).from - dayOf(now).from) / DAY)
  const word = days === 0 ? 'Today' : days === 1 ? 'Tomorrow' : days === -1 ? 'Yesterday' : days > 1 && days < 7 ? weekdayOf(at) : `${new Date(at).getDate()} ${MONTH[new Date(at).getMonth()]}`
  return `${word}, ${clockOf(at)}`
}

export function agoOf(at: number, now: number): string {
  const ms = Math.max(0, now - at)
  if (ms < MINUTE) return 'just now'
  if (ms < HOUR) return `${Math.floor(ms / MINUTE)} min ago`
  return ms < DAY ? `${Math.floor(ms / HOUR)} h ago` : `${Math.floor(ms / DAY)} d ago`
}

/** "8 s", "4 min", "1 h 5 min". */
export function tookOf(ms: number): string {
  const s = Math.max(1, Math.round(ms / 1000))
  if (s < 60) return `${s} s`
  const min = Math.round(s / 60)
  if (min < 60) return `${min} min`
  return min % 60 ? `${Math.floor(min / 60)} h ${min % 60} min` : `${min / 60} h`
}

// --- when it fires, in words -------------------------------------------------------------------------

const DAY_NAME: Record<string, string> = { Mon: 'Mondays', Tue: 'Tuesdays', Wed: 'Wednesdays', Thu: 'Thursdays', Fri: 'Fridays', Sat: 'Saturdays', Sun: 'Sundays' }
const listed = (items: readonly string[]): string => (items.length < 2 ? (items[0] ?? '') : `${items.slice(0, -1).join(', ')} and ${items[items.length - 1]}`)

function everyOf(ms: number): string | null {
  const [n, unit] = ms <= 0 || ms % 1000 ? [0, ''] : ms % DAY === 0 ? [ms / DAY, 'day'] : ms % HOUR === 0 ? [ms / HOUR, 'hour'] : ms % MINUTE === 0 ? [ms / MINUTE, 'minute'] : [ms / 1000, 'second']
  return n === 0 ? null : n === 1 ? `Every ${unit}` : `Every ${n} ${unit}s`
}

/** "Every day at 06:00", "Mondays at 18:00", "Every 6 hours"; the expression itself when nothing says it exactly. */
export function phraseOf(row: Pick<ScheduleRow, 'description' | 'expression' | 'timezone'>, now: number, viewer: string): string {
  const d = row.description
  const raw = row.timezone === viewer ? row.expression : `${row.expression} ${row.timezone}`
  if (d.kind === 'every') return everyOf(d.every_ms) ?? raw
  if (d.kind === 'custom') return raw
  if (d.kind === 'once') return `Once, ${whenOf(d.at, now).replace(/^(Today|Tomorrow|Yesterday)/, (w) => w.toLowerCase())}`
  const days = d.kind === 'daily' ? 'Every day' : d.kind === 'weekdays' ? 'Weekdays' : d.days.length === 1 ? (DAY_NAME[d.days[0] ?? ''] ?? '') : listed(d.days)
  const zone = d.timezone === viewer ? '' : ` in ${d.timezone.slice(d.timezone.lastIndexOf('/') + 1).replace(/_/g, ' ')}`
  const { times } = d
  return times.length <= 3 ? `${days} at ${listed(times)}${zone}` : `${days}, ${times.length} times from ${times[0]} to ${times[times.length - 1]}${zone}`
}

/** What the Next column says; `at` is false for a word that is not a time. */
export function nextOf(row: Pick<ScheduleRow, 'broken' | 'enabled' | 'origin' | 'next_at'>, now: number): { word: string; at: boolean } {
  if (row.broken) return { word: "Can't run", at: false }
  if (!row.enabled) return { word: row.origin === 'saved' ? 'Paused' : 'Its worker is away', at: false }
  if (row.next_at == null) return { word: 'Ended', at: false }
  const ms = row.next_at - now
  if (ms < MINUTE) return { word: 'Now', at: true }
  return { word: ms < HOUR ? `In ${Math.round(ms / MINUTE)} min` : whenOf(row.next_at, now), at: true }
}

// --- how it went ---------------------------------------------------------------------------------------

export type RunTone = 'ok' | 'failed' | 'sent' | 'missed' | 'running'

export function toneOfRun(status: RunStatus): RunTone {
  if (status === 'failed' || status === 'blocked' || status === 'interrupted') return 'failed'
  return status === 'skipped' || status === 'missed' ? 'missed' : status
}

const WENT: Record<RunStatus, string> = { running: 'Running', ok: 'OK', failed: 'Failed', blocked: 'Blocked', interrupted: 'Interrupted', skipped: 'Skipped', missed: 'Missed', sent: 'Sent' }
export const wentOf = (status: RunStatus): string => WENT[status]

export const runAt = (run: Pick<CronRun, 'started_at' | 'scheduled_at'>): number | null => run.started_at ?? run.scheduled_at ?? null

/**
 * The Last run column. A schedule written in code or made by the chat only knows that its call went out, so it says
 * Sent, never OK.
 */
export function lastOf(row: Pick<ScheduleRow, 'origin' | 'last' | 'running' | 'fires'>, fires: ScheduleFires | undefined, now: number): { tone: RunTone; word: string; at: number | null } | null {
  if (row.running) return { tone: 'running', word: 'Running', at: null }
  if (row.last) {
    const status = row.origin === 'saved' || row.last.status !== 'ok' ? row.last.status : 'sent'
    return { tone: toneOfRun(status), word: wentOf(status), at: runAt(row.last) }
  }
  if (row.origin === 'saved' || row.fires === 0) return null
  const past = (fires?.fires ?? []).filter((at) => at <= now)
  return { tone: 'sent', word: 'Sent', at: past.length > 0 ? (past[past.length - 1] ?? null) : null }
}

// --- the day as a lane -----------------------------------------------------------------------------------

export interface LaneMark {
  /** 0 to 100, from midnight to midnight. */
  x: number
  kind: RunTone | 'next' | 'later' | 'tick'
  small: boolean
}

export interface Lane {
  marks: LaneMark[]
  now: number
  /** Paused, or cannot run: hatched, with no marks. */
  off: boolean
  /** The same in words. */
  label: string
}

/** Past this many in a day a run is no longer a dot of its own: the lane shows ticks. */
export const LANE_FIRES = 48
const OFTEN = 8
const TICKS = 47

export function laneOf(row: ScheduleRow, fires: ScheduleFires | undefined, day: Day, now: number): Lane {
  const place = (at: number) => Math.min(100, Math.max(0, ((at - day.from) / (day.to - day.from)) * 100))
  const inDay = (at: number) => at >= day.from && at < day.to
  const base = { now: place(now), off: false }
  if (row.broken || !row.enabled) return { ...base, off: true, marks: [], label: row.broken ? "Can't run" : 'Paused' }
  const odd = (fires?.runs ?? []).filter((r) => inDay(r.at) && toneOfRun(r.status) !== 'sent')
  if (fires?.band) {
    const spans = fires.band.spans
    const ticks = Array.from({ length: TICKS }, (_, i) => day.from + ((i + 1) / (TICKS + 1)) * (day.to - day.from)).filter((at) => spans.some((s) => at >= s.from && at <= s.to))
    const failed = odd.filter((r) => toneOfRun(r.status) === 'failed')
    return {
      ...base,
      marks: [...ticks.map((at): LaneMark => ({ x: place(at), kind: 'tick', small: true })), ...failed.map((r): LaneMark => ({ x: place(r.at), kind: 'failed', small: false }))],
      label: `${fires.band.count} times today${failed.length > 0 ? `, ${failed.length} failed` : ''}`,
    }
  }
  const all = (fires?.fires ?? []).filter(inDay)
  const small = all.length > OFTEN
  const known = new Map(odd.map((r) => [r.at, toneOfRun(r.status)]))
  const past = (at: number): RunTone => known.get(at) ?? (row.origin === 'saved' && !(fires?.known_from != null && at < fires.known_from) ? 'ok' : 'sent')
  const next = all.find((at) => at > now && (row.next_at == null || at >= row.next_at))
  const marks = all.map((at): LaneMark => {
    const kind = at <= now ? past(at) : at === next ? 'next' : 'later'
    return { x: place(at), kind, small: small && kind !== 'failed' && kind !== 'next' }
  })
  const seen = new Set(all)
  for (const r of odd) if (!seen.has(r.at)) marks.push({ x: place(r.at), kind: toneOfRun(r.status), small: small && toneOfRun(r.status) !== 'failed' })
  const count = (kind: LaneMark['kind']) => marks.filter((m) => m.kind === kind).length
  const words = [
    [count('ok'), 'ran'],
    [count('sent'), 'sent'],
    [count('failed'), 'failed'],
    [count('missed'), 'missed'],
    [count('running'), 'running'],
  ].filter(([n]) => (n as number) > 0).map(([n, w]) => `${n} ${w}`)
  if (next != null) words.push(`next at ${clockOf(next)}`)
  return { ...base, marks, label: words.length > 0 ? `Today: ${words.join(', ')}` : 'Nothing today' }
}

/** One lane for all of the workers' housekeeping. */
export function housekeepingLane(rows: readonly ScheduleRow[], fires: ReadonlyMap<string, ScheduleFires>, day: Day, now: number): Lane {
  const at = new Set<number>()
  let often = false
  for (const row of rows) {
    const f = fires.get(row.id)
    if (f?.band) often = true
    for (const x of laneOf(row, f, day, now).marks) at.add(Math.round((x.x / 100) * (TICKS + 1)))
  }
  const slots = often ? Array.from({ length: TICKS }, (_, i) => i + 1) : [...at].sort((a, b) => a - b)
  return { now: laneNow(day, now), off: false, marks: slots.map((s) => ({ x: (s / (TICKS + 1)) * 100, kind: 'tick' as const, small: true })), label: `${rows.length} housekeeping schedules` }
}

const laneNow = (day: Day, now: number) => Math.min(100, Math.max(0, ((now - day.from) / (day.to - day.from)) * 100))

// --- the list --------------------------------------------------------------------------------------------

/** What it starts, for its icon. */
export function startsOf(row: Pick<ScheduleRow, 'target'>): 'agent' | 'workflow' | 'function' {
  const t = row.target
  if (!t || 'agent' in t) return 'agent'
  return t.function_id.startsWith('workflow::') ? 'workflow' : 'function'
}

export function scheduleName(row: Pick<ScheduleRow, 'name' | 'target' | 'origin'>): { name: string; mono: boolean } {
  const fn = row.target && 'function_id' in row.target ? row.target.function_id : null
  if (row.name) return { name: row.name, mono: row.name === fn }
  return fn ? { name: fn, mono: true } : { name: row.origin === 'chat' ? 'A chat’s schedule' : 'Schedule', mono: false }
}

/** What a fire runs, for the flow: the instruction, the workflow or the function. */
export function doesOf(row: Pick<ScheduleRow, 'target' | 'owner'>): { word: string; mono: boolean } {
  const t = row.target
  if (!t) return { word: `Wakes ${row.owner.name ? `“${row.owner.name}”` : 'its chat'}`, mono: false }
  if ('agent' in t) return { word: t.agent.prompt?.trim().split('\n')[0] || 'Starts an agent', mono: false }
  const input = (t.input ?? {}) as { workflow_id?: unknown; name?: unknown }
  const workflow = t.function_id.startsWith('workflow::') ? (input.name ?? input.workflow_id) : null
  return typeof workflow === 'string' ? { word: workflow, mono: false } : { word: t.function_id, mono: true }
}

export function ownerOf(row: Pick<ScheduleRow, 'owner'>): { kind: 'you' | 'worker' | 'chat'; word: string } {
  const { kind, name } = row.owner
  if (kind === 'worker') return { kind: 'worker', word: name || 'A worker' }
  return kind === 'person' ? { kind: 'you', word: 'You' } : { kind: 'chat', word: 'The chat' }
}

export function splitHousekeeping(rows: readonly ScheduleRow[]): { rows: ScheduleRow[]; internal: ScheduleRow[] } {
  return { rows: rows.filter((r) => !r.internal), internal: rows.filter((r) => r.internal) }
}

export type ScheduleSort = 'next' | 'name'
export const SCHEDULE_SORTS: { value: ScheduleSort; label: string }[] = [
  { value: 'next', label: 'Next run' },
  { value: 'name', label: 'Name' },
]

/** The next to run first; what is paused, ended or broken after them. */
export function sortSchedules(rows: readonly ScheduleRow[], sort: ScheduleSort): ScheduleRow[] {
  const name = (r: ScheduleRow) => scheduleName(r).name.toLowerCase()
  const next = (r: ScheduleRow) => (r.enabled && !r.broken ? (r.next_at ?? Number.MAX_SAFE_INTEGER) : Number.POSITIVE_INFINITY)
  const byName = (a: ScheduleRow, b: ScheduleRow) => name(a).localeCompare(name(b))
  return [...rows].sort((a, b) => (sort === 'name' ? byName(a, b) : next(a) === next(b) ? byName(a, b) : next(a) - next(b)))
}

export function scheduleCounts(rows: readonly ScheduleRow[]): { total: number; failed: number; paused: number } {
  return {
    total: rows.length,
    failed: rows.filter((r) => r.broken || (r.last && toneOfRun(r.last.status) === 'failed')).length,
    paused: rows.filter((r) => !r.broken && !r.enabled && r.origin === 'saved').length,
  }
}

/** "n schedules · n failed · n paused". */
export function scheduleWords(c: ReturnType<typeof scheduleCounts>): CountWord[] {
  const all: CountWord[] = [
    { id: 'schedules', n: c.total, word: c.total === 1 ? 'schedule' : 'schedules' },
    { id: 'stuck', n: c.failed, word: 'failed' },
    { id: 'paused', n: c.paused, word: 'paused' },
  ]
  return all.filter((w) => w.id === 'schedules' || w.n > 0)
}

// --- the detail -------------------------------------------------------------------------------------------

/** The last runs as bars, the oldest first: the height is how long each took. */
export function runBars(runs: readonly CronRun[]): { id: string; height: number; tone: RunTone; label: string }[] {
  const shown = runs.filter((r) => r.took_ms != null).slice(0, 14).reverse()
  const longest = Math.max(1, ...shown.map((r) => r.took_ms ?? 0))
  return shown.map((r, i) => ({
    id: r.id,
    height: Math.max(12, Math.round(((r.took_ms ?? 0) / longest) * 100)),
    tone: toneOfRun(r.status),
    label: `Run ${i + 1} of ${shown.length}, ${wentOf(r.status).toLowerCase()}, ${tookOf(r.took_ms ?? 0)}`,
  }))
}

/** A run of a workflow has no id of the run it started: it is the one that began while the call was out. */
export function runStarted<T extends { kind: string; started_at?: number | null }>(run: CronRun, candidates: readonly T[]): T | null {
  const from = run.started_at
  if (from == null) return null
  const to = from + (run.took_ms ?? 0)
  return candidates.find((a) => a.kind === 'workflow.run' && a.started_at != null && a.started_at >= from && a.started_at <= to) ?? null
}

// --- Every… ------------------------------------------------------------------------------------------------

/** "day at 06:00", or one day of the week at a time. */
export interface Every {
  day: 'day' | 'MON' | 'TUE' | 'WED' | 'THU' | 'FRI' | 'SAT' | 'SUN'
  time: string
}

export const EVERY_DAYS: { value: Every['day']; label: string }[] = [
  { value: 'day', label: 'day' },
  { value: 'MON', label: 'Monday' },
  { value: 'TUE', label: 'Tuesday' },
  { value: 'WED', label: 'Wednesday' },
  { value: 'THU', label: 'Thursday' },
  { value: 'FRI', label: 'Friday' },
  { value: 'SAT', label: 'Saturday' },
  { value: 'SUN', label: 'Sunday' },
]

/** The six-field expression cron reads. Null while the time is not whole. */
export function expressionOf(every: Every): string | null {
  const m = /^(\d{1,2}):(\d{2})$/.exec(every.time)
  if (!m || Number(m[1]) > 23 || Number(m[2]) > 59) return null
  return `0 ${Number(m[2])} ${Number(m[1])} * * ${every.day === 'day' ? '*' : every.day}`
}

/** The two pickers for a schedule that already is one; null when its rule says more than they can. */
export function everyFrom(row: Pick<ScheduleRow, 'description' | 'timezone'>, viewer: string): Every | null {
  const d = row.description
  if ((d.kind !== 'daily' && d.kind !== 'weekly') || d.times.length !== 1 || d.timezone !== viewer || !/^\d{2}:\d{2}$/.test(d.times[0] ?? '')) return null
  if (d.kind === 'daily') return { day: 'day', time: d.times[0] ?? '' }
  const day = d.days.length === 1 ? (d.days[0] ?? '').toUpperCase() : ''
  return EVERY_DAYS.some((e) => e.value === day) ? { day: day as Every['day'], time: d.times[0] ?? '' } : null
}

/** The next seven days, from the first that can still run, each with whether it runs; `next` is the first run. */
export function weekOf(fires: readonly number[], now: number): { day: string; runs: boolean; next: boolean }[] {
  const first = fires[0]
  const start = first != null && first < dayOf(now).to ? 0 : 1
  return Array.from({ length: 7 }, (_, i) => {
    const day = dayOf(now, start + i)
    const at = fires.find((f) => f >= day.from && f < day.to)
    return { day: weekdayOf(day.from), runs: at != null, next: at != null && at === first }
  })
}
