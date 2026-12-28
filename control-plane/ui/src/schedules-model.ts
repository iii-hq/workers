/**
 * Schedules (review 2.4), read from the cron worker. What a schedule is, when it fires in words and its day as a
 * lane come from the cron worker's own app (`cron/native-ui/src/model`), so the two never say one in two ways. Here is
 * only what this screen adds: the lens, the order, and what an agent or a workflow is.
 */

import { type AgentTarget, list, obj, type Run, type RunStatus, readFires, readListing, readRuns, readSchedule, type Runs, type Schedule, type Window } from '@iii-workers/cron-native-ui/src/model/api'
import { nextOf as nextFire } from '@iii-workers/cron-native-ui/src/model/fires'
import { barsOf } from '@iii-workers/cron-native-ui/src/model/runs'
import { say } from '@iii-workers/cron-native-ui/src/model/say'
import { EVERY_DAY, expressionOf, type Form, sentenceOf, whenOf as formOf, WORKDAYS } from '@iii-workers/cron-native-ui/src/model/sentence'
import { type Clock, clockTime, midnight, parts, tookText, WEEKDAY_NAMES, WEEKDAYS, whenText } from '@iii-workers/cron-native-ui/src/model/time'
import { tracks } from '@iii-workers/cron-native-ui/src/model/tracks'
import { cadenceOf, isBad, nameOf, noteOf, stateOf, wentText } from '@iii-workers/cron-native-ui/src/model/words'
import type { CountWord } from './first'
import type { ActivitySummary } from './types'

export { barsOf, cadenceOf, type Clock, type Run, type Runs, type Schedule, tookText, whenText }

/** A schedule as this screen lists it: what the cron app reads, and the two marks only the Console shows. */
export interface ScheduleRow extends Schedule {
  /** A worker's own housekeeping. */
  internal: boolean
  /** What it sends is hidden from this caller: it cannot be edited here. */
  redacted: boolean
}

export interface Schedules {
  rows: ScheduleRow[]
  window: Window
  /** From when a schedule's runs are known: what came before is not claimed. */
  knownFrom: ReadonlyMap<string, number>
  clock: Clock
  /** The newest call of each one that is not saved here, from the same list its detail shows. */
  sent: ReadonlyMap<string, Run>
  /** What Run now was pressed for on this page. */
  asked: ReadonlyMap<string, AskedRun>
}

/** Run now was pressed: the newest run there was then, and when. */
export interface AskedRun {
  after: string | null
  at: number
}

const rowOf = (raw: unknown): ScheduleRow | null => {
  const schedule = readSchedule(raw)
  const o = obj(raw)
  return schedule && { ...schedule, internal: o?.internal === true, redacted: o?.redacted === true }
}

export function readSchedules(listed: unknown, fires: unknown, day: Day, sent: ReadonlyMap<string, Run> = new Map()): Schedules {
  const { clock } = readListing(listed)
  return {
    clock,
    sent,
    asked: new Map(),
    rows: list(obj(listed)?.schedules).flatMap((raw) => rowOf(raw) ?? []),
    window: readFires(fires, day.from, day.to),
    knownFrom: new Map(list(obj(fires)?.schedules).flatMap((raw) => {
      const o = obj(raw)
      return typeof o?.id === 'string' && typeof o.known_from === 'number' ? [[o.id, o.known_from] as const] : []
    })),
  }
}

/** Those whose last call has to be asked for: the worker keeps the runs of the saved ones only. A worker's housekeeping only once somebody ran it. */
export const unsaved = (listed: unknown, asked: ReadonlyMap<string, AskedRun> = new Map()): string[] => list(obj(listed)?.schedules).flatMap((raw) => rowOf(raw) ?? []).filter((r) => r.origin !== 'saved' && (!r.internal || asked.has(r.id))).map((r) => r.id)

/** The chat that made it, by name when the control plane knows it: the cron worker may only know that it was a chat. */
export function ownedBy(row: ScheduleRow, activity: Pick<ActivitySummary, 'chat'> | null): ScheduleRow {
  const chat = activity?.chat
  if (row.origin !== 'chat' || !chat) return row
  const name = chat.name ?? row.owner.name
  return { ...row, name: row.name ?? name, owner: { ...row.owner, name, sessionId: chat.session_id } }
}

export const readOne = (answer: unknown): ScheduleRow | null => rowOf(obj(answer)?.schedule)
export { readRuns }

// --- the person's clock ------------------------------------------------------------------------------

const MINUTE = 60_000
const HOUR = 60 * MINUTE
const DAY = 24 * HOUR

export interface Day {
  from: number
  to: number
}

/** The browser's day, asked for before the worker has said anything about its clock. */
export function dayOf(at: number): Day {
  const d = new Date(at)
  return { from: new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime(), to: new Date(d.getFullYear(), d.getMonth(), d.getDate() + 1).getTime() }
}

export function agoOf(at: number, now: number): string {
  const ms = Math.max(0, now - at)
  if (ms < MINUTE) return 'just now'
  if (ms < HOUR) return `${Math.floor(ms / MINUTE)} min ago`
  return ms < DAY ? `${Math.floor(ms / HOUR)} h ago` : `${Math.floor(ms / DAY)} d ago`
}

/** What the Next column says; `at` is false for a word that is not a time. */
export function nextOf(row: Schedule, all: Pick<Schedules, 'window' | 'clock'>, now: number): { word: string; at: number | null } {
  const at = row.broken ? null : nextFire(row, all.window.fires.get(row.id), now)
  // Its time came and only the worker can say the one after: until it does, it is running.
  if (at === null) return { word: row.enabled && !row.broken && row.nextAt !== null ? 'Now' : stateOf(row), at }
  const ms = at - now
  if (ms < MINUTE) return { word: 'Now', at }
  return { word: ms < HOUR ? `In ${Math.round(ms / MINUTE)} min` : whenText(all.clock, at, now), at }
}

// --- how it went ---------------------------------------------------------------------------------------

export type RunTone = 'ok' | 'failed' | 'sent' | 'missed' | 'running'

export function toneOfRun(status: RunStatus): RunTone {
  if (isBad(status)) return 'failed'
  return status === 'skipped' || status === 'missed' ? 'missed' : (status as RunTone)
}

export const runAt = (run: Pick<Run, 'startedAt' | 'scheduledAt'>): number | null => run.startedAt ?? run.scheduledAt

/** For how long an answer may still come: after that a call without one is not confirmed. */
const AWAITED = 10 * MINUTE

/** One whose end may still come, asked for or on time. Of a chat that was notified on time, nothing comes. */
const isStarted = (run: Run, now: number): boolean => run.status === 'sent' && (run.scheduledAt === null || !run.sessionId) && now - (runAt(run) ?? 0) < AWAITED

export const toneOf = (run: Run, now: number): RunTone => (isStarted(run, now) ? 'running' : toneOfRun(run.status))
export const wentOf = (run: Run, now: number): string => (isStarted(run, now) ? 'Started' : wentText(run))

/** Why it did not go well, when there is something to say. */
export const whyOf = (run: Run, clock: Clock): string | null => (isBad(run.status) || run.status === 'skipped' || run.status === 'missed' ? noteOf(run, clock) : null)

/**
 * The Last run column. Of a schedule written in code or made by a chat the cron worker says how the last call went when
 * the engine does; else it is not confirmed, never that it passed.
 */
export function lastOf(row: Schedule, all: Pick<Schedules, 'sent' | 'asked'>, now: number): { tone: RunTone; word: string; at: number | null; why: string | null } | null {
  if (row.saved?.running.length) return { tone: 'running', word: 'Running', at: null, why: null }
  if (isToCome(row, all, now)) return { tone: 'running', word: 'Started', at: null, why: null }
  const last = newestOf(row, all.sent)
  return last ? { tone: toneOf(last, now), word: wentOf(last, now), at: runAt(last), why: last.error } : null
}

export const newestOf = (row: Schedule, sent: ReadonlyMap<string, Run>): Run | null => (row.saved ? row.saved.last : sent.get(row.id)) ?? null

/** Run now was pressed, and the run it made is not here yet; a saved one is, once it ends. */
function isToCome(row: Schedule, { sent, asked }: Pick<Schedules, 'sent' | 'asked'>, now: number, within = AWAITED): boolean {
  const it = asked.get(row.id)
  return it !== undefined && now - it.at < within && (newestOf(row, sent)?.id ?? null) === it.after
}

/**
 * No event tells of a run of a schedule in code or of a chat: the list is read again once its next time came, and while
 * how its last call went may still come.
 */
export function isBehind(all: Pick<Schedules, 'rows' | 'sent' | 'asked'>, now: number): boolean {
  return all.rows.some((r) => !r.saved && r.enabled && r.nextAt !== null && r.nextAt <= now) || isAwaited(all, now, AWAITED)
}

/** Whether a call that went out, or was asked for, in the last `within` has no answer yet, and may have one. */
export const isAwaited = (all: Pick<Schedules, 'rows' | 'sent' | 'asked'>, now: number, within = MINUTE): boolean =>
  all.rows.some((row) => isToCome(row, all, now, within)) || [...all.sent.values()].some((run) => run.status === 'sent' && !run.sessionId && now - (runAt(run) ?? 0) < within)

/** What "Not confirmed" means, under the runs that say it. */
export function sentNote(runs: readonly Run[], now: number): string | null {
  const sent = runs.find((run) => run.status === 'sent' && (run.sessionId || !isStarted(run, now)))
  if (!sent) return null
  return sent.sessionId ? 'Each run notifies the chat. How its agent did is in the chat.' : 'Not confirmed: it was called, and the engine has no answer from it. It may have failed, or still be running.'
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

/** The lanes of the day, one per schedule: the cron app's tracks as places from midnight to midnight. */
export function lanesOf(all: Schedules, now: number): Map<string, Lane> {
  const { from, to } = all.window
  const place = (at: number) => Math.min(100, Math.max(0, ((at - from) / (to - from)) * 100))
  const lanes = tracks({ store: 'ready', durable: true, clock: all.clock, schedules: all.rows }, all.window, new Map(), 1, now).tracks
  const byId = new Map(lanes.map((t) => [t.id, t]))
  return new Map(
    all.rows.map((row): [string, Lane] => {
      const base = { now: place(now), off: false }
      const track = byId.get(row.id)
      if (row.broken || !row.enabled || !track) return [row.id, { ...base, off: true, marks: [], label: stateOf(row) }]
      const marks = track.marks ?? []
      if (track.band) {
        const { band } = track
        const failed = marks.filter((m) => m.state === 'failed')
        const ticks = Array.from({ length: TICKS }, (_, i) => from + ((i + 1) / (TICKS + 1)) * (to - from)).filter((at) => at >= (band.from ?? from) && at <= (band.to ?? to))
        const times = all.window.fires.get(row.id)?.band?.count ?? 0
        return [
          row.id,
          {
            ...base,
            marks: [...ticks.map((at): LaneMark => ({ x: place(at), kind: 'tick', small: true })), ...failed.map((m): LaneMark => ({ x: place(m.at), kind: 'failed', small: false }))],
            label: `${times} times today${failed.length > 0 ? `, ${failed.length} failed` : ''}`,
          },
        ]
      }
      const known = all.knownFrom.get(row.id)
      const next = nextFire(row, all.window.fires.get(row.id), now)
      const kindOf = (m: (typeof marks)[number]): LaneMark['kind'] => {
        if (m.state && m.state !== 'ok') return m.state as RunTone
        if (m.at > now) return m.at === next ? 'next' : 'later'
        return row.saved && !(known != null && m.at < known) ? 'ok' : 'sent'
      }
      const small = marks.length > OFTEN
      const drawn = marks.map((m): LaneMark => {
        const kind = kindOf(m)
        return { x: place(m.at), kind, small: small && kind !== 'failed' && kind !== 'next' }
      })
      const count = (kind: LaneMark['kind']) => drawn.filter((m) => m.kind === kind).length
      const said = { ok: 'passed', sent: 'called', failed: 'failed', missed: 'missed', running: 'running' } as const
      const words = (['ok', 'sent', 'failed', 'missed', 'running'] as const).flatMap((kind) => (count(kind) > 0 ? [`${count(kind)} ${said[kind]}`] : []))
      if (next != null && next < to) words.push(`next at ${clockTime(all.clock, next)}`)
      return [row.id, { ...base, marks: drawn, label: words.length > 0 ? `Today: ${words.join(', ')}` : 'Nothing today' }]
    }),
  )
}

/** One lane for all of the workers' housekeeping: a tick for each stretch of the day something runs in. */
export function housekeepingLane(lanes: readonly Lane[]): Lane {
  const at = new Set(lanes.flatMap((lane) => lane.marks.map((m) => Math.round((m.x / 100) * (TICKS + 1)))))
  return { now: lanes[0]?.now ?? 0, off: false, marks: [...at].sort((a, b) => a - b).map((s) => ({ x: (s / (TICKS + 1)) * 100, kind: 'tick', small: true })), label: `${lanes.length} housekeeping schedules` }
}

// --- the list --------------------------------------------------------------------------------------------

/** What it starts, for its icon. */
export function startsOf(row: Pick<Schedule, 'target'>): 'agent' | 'workflow' | 'function' {
  const t = row.target
  return t?.kind !== 'function' ? 'agent' : t.fn.startsWith('workflow::') ? 'workflow' : 'function'
}

export const scheduleName = (row: Schedule): { name: string; mono: boolean } => ({ name: nameOf(row), mono: row.target?.kind === 'function' && nameOf(row) === row.target.fn })

/** What a fire runs, for the flow: the instruction, the workflow or the function. */
export function doesOf(row: Pick<Schedule, 'target' | 'owner'>): { word: string; mono: boolean } {
  const t = row.target
  if (!t) return { word: `Wakes ${row.owner.name ? `“${row.owner.name}”` : 'its chat'}`, mono: false }
  if (t.kind === 'agent') return { word: t.prompt?.trim().split('\n')[0] || 'Starts an agent', mono: false }
  const input = obj(t.input)
  const workflow = t.fn.startsWith('workflow::') ? (input?.name ?? input?.workflow_id) : null
  return typeof workflow === 'string' ? { word: workflow, mono: false } : { word: t.fn, mono: true }
}

/** The Owner column, in a word: the cron app's longer words are its title. */
export function ownerOf(row: Pick<Schedule, 'owner'>): { kind: 'you' | 'worker' | 'chat'; word: string } {
  const { kind, name } = row.owner
  if (kind === 'worker') return { kind: 'worker', word: name || 'A worker' }
  return kind === 'person' ? { kind: 'you', word: 'You' } : { kind: 'chat', word: name || 'A chat' }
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
  const next = (r: ScheduleRow) => (r.enabled && !r.broken ? (r.nextAt ?? Number.MAX_SAFE_INTEGER) : Number.POSITIVE_INFINITY)
  const byName = (a: ScheduleRow, b: ScheduleRow) => nameOf(a).toLowerCase().localeCompare(nameOf(b).toLowerCase())
  return [...rows].sort((a, b) => (sort === 'name' ? byName(a, b) : next(a) === next(b) ? byName(a, b) : next(a) - next(b)))
}

export function scheduleCounts(rows: readonly ScheduleRow[], all: Pick<Schedules, 'sent' | 'asked'>, now: number): { total: number; failed: number; paused: number } {
  return {
    total: rows.length,
    failed: rows.filter((r) => r.broken || lastOf(r, all, now)?.tone === 'failed').length,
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

/** A run of a workflow has no id of the run it started: it is the one that began while the call was out. */
export function runStarted<T extends { kind: string; started_at?: number | null }>(run: Pick<Run, 'startedAt' | 'tookMs'>, candidates: readonly T[]): T | null {
  const from = run.startedAt
  if (from == null) return null
  const to = from + (run.tookMs ?? 0)
  return candidates.find((a) => a.kind === 'workflow.run' && a.started_at != null && a.started_at >= from && a.started_at <= to) ?? null
}

/** An agent's target as `cron::schedules::update` takes it: all of it, with the new instruction. */
export function targetWith(t: AgentTarget, prompt: string): { agent: Record<string, string> } {
  const all = { prompt, session_id: t.sessionId, profile: t.profile, model: t.model, folder: t.folder }
  return { agent: Object.fromEntries(Object.entries(all).filter((e): e is [string, string] => e[1] != null)) }
}

// --- Every… ------------------------------------------------------------------------------------------------

export type { Form }
export const EVERY_MORNING: Form = { kind: 'days', days: EVERY_DAY, times: ['06:00'] }

/** The day picker: every day, the working week, or one day of it. */
export const EVERY_DAYS: { value: string; label: string }[] = [
  { value: EVERY_DAY.join(''), label: 'day' },
  { value: WORKDAYS.join(''), label: 'weekday' },
  ...WEEKDAY_NAMES.map((label, i) => ({ value: String(i), label })),
]
export const daysOf = (value: string): number[] => [...value].map(Number)

/** The two pickers' value for a form; null for one that says more than they can. */
export function pickedOf(form: Form): { day: string; time: string } | null {
  if (form.kind !== 'days' || form.times.length !== 1) return null
  const day = form.days.join('')
  return EVERY_DAYS.some((d) => d.value === day) ? { day, time: form.times[0] ?? '' } : null
}

/** The rule cron reads, or why there is none. */
export { expressionOf }

/** A form as the cron app says it, "Every weekday at 09:00"; the zone only when it is not the person's. */
export function sayForm(form: Form, timezone: string, viewer: string): string {
  const words = sentenceOf(form, timezone, new Date().getFullYear()).map((part) => (typeof part === 'string' ? part : 'id' in part && part.id === 'zone' && timezone === viewer ? null : part.text))
  const said = words.flatMap((word, i) => (word === null || (words[i + 1] === null && i < words.length - 1) ? [] : [word]))
  return said.join(' ').replace(/ ,/g, ',')
}

/** A saved schedule as the form that says it, and the zone it is read in. */
export const everyFrom = (row: Schedule, clock: Clock): { form: Form; timezone: string } => formOf(row, clock)

/** What a typed line asks for, when it is one: "weekdays at 9, summarise open PRs". */
export function heard(line: string, clock: Clock, now: number, zones: readonly string[]): { form: Form; timezone: string; task: string } | null {
  const said = say(line, clock, now, zones)
  return 'form' in said && said.task ? { form: said.form, timezone: said.timezone ?? clock.timezone, task: said.task } : null
}

/** The next seven days, from the first that can still run, each with whether it runs; `next` is the first run. */
export function weekOf(fires: readonly number[], clock: Clock, now: number): { day: string; runs: boolean; next: boolean }[] {
  const first = fires[0]
  const start = first != null && first < midnight(clock, now, 1) ? 0 : 1
  return Array.from({ length: 7 }, (_, i) => {
    const from = midnight(clock, now, start + i)
    const at = fires.find((f) => f >= from && f < midnight(clock, now, start + i + 1))
    return { day: WEEKDAYS[parts(clock, from).weekday] ?? '', runs: at != null, next: at != null && at === first }
  })
}
