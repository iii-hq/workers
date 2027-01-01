/**
 * What `cron::schedules::list` answers, as far as the console shows it, and
 * how it reads. An entry that is not what it should be is left out and the
 * others stay, so an older or a newer worker never empties a list.
 */

import { formatDateTime } from '@iii-dev/console-ui/format'

type Json = Record<string, unknown>

const asRecord = (value: unknown): Json | undefined =>
  typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Json) : undefined
const asText = (value: unknown): string | undefined => (typeof value === 'string' && value ? value : undefined)
const asNumber = (value: unknown): number | undefined =>
  typeof value === 'number' && Number.isFinite(value) ? value : undefined
const asList = (value: unknown): unknown[] => (Array.isArray(value) ? value : [])

/** When a schedule fires, as the worker says it. `custom`: only the expression says it. */
export type Cadence =
  /** At every instant `t` (epoch ms) with `t % everyMs === phaseMs`. */
  | { kind: 'every'; everyMs: number; phaseMs: number }
  /** Days count from Monday, 0; times are `HH:MM` or `HH:MM:SS` on the clock of `timezone`. */
  | { kind: 'days'; days: number[]; times: string[]; timezone: string }
  | { kind: 'once'; at: number }
  | { kind: 'custom' }

/** What the schedule or a run in progress waits for. */
export interface Waiting {
  /** `limit`: the usage limit. `provider_away`, `signed_out`, `answer`. A newer worker may name others. */
  reason: string
  /** When it goes on, epoch ms. Only while `named` or `started`; else the worker's own guess, which it moves on. */
  until?: number
  /** The provider said that it can work again then. */
  named: boolean
  /** How many times have passed. */
  passed: number
  /** The run in progress is what waits: it goes on by itself, and nothing is sent again. */
  started: boolean
}

export type Filter = { path: string; op: 'equals' | 'not_equals' | 'one_of'; values: string[] }
export type Webhook = {
  endpoint: string
  generation?: string
  signature: 'github' | 'plain'
  filters: Filter[]
}

/** When something runs: a saved schedule, or a reminder an agent set. */
export interface Timing {
  expression: string
  timezone: string
  cadence: Cadence
  /** Its next run, epoch ms. Absent when there is none to come. */
  nextAt?: number
}

/** A saved schedule. */
export interface Schedule extends Timing {
  revision?: number
  webhook?: Webhook
  id: string
  name: string
  enabled: boolean
  /** The state worker is not there, and without it no saved schedule runs. */
  stopped: boolean
  waiting?: Waiting
  /** From then on nothing runs any more, epoch ms. */
  endsAt?: number
  /** How many of its runs are in progress. */
  running: number
  /** The runs in progress, the latest last. */
  runningIds: string[]
  /** How its latest run went, as the worker calls it: a newer one may have a word this page doesn't know. */
  last?: {
    status: string
    error?: string
    quiet?: boolean
    nothingToDo?: boolean
    /** Why there was nothing to do, in the check's words. */
    reason?: string
    chat?: string
    previousChat?: string
    webhook?: boolean
  }
  /** The chat its prompts go to. One that calls a function has none. */
  chat?: string
  /** Somebody chose that chat; otherwise it is its own, made for its first prompt. */
  chatChosen: boolean
  freshSession?: boolean
  /** How many runs it has started. */
  fires: number
  /** What it calls, when it starts no agent. */
  functionId?: string
  /** Why it cannot run. Nothing else of it counts then: it can only be deleted. */
  broken?: string
}

const DAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun']
const EVERY_DAY = [0, 1, 2, 3, 4, 5, 6]

function readCadence(value: unknown): Cadence {
  const raw = asRecord(value)
  if (raw?.kind === 'every') {
    const everyMs = asNumber(raw.every_ms)
    if (everyMs && everyMs > 0) return { kind: 'every', everyMs, phaseMs: asNumber(raw.phase_ms) ?? 0 }
  }
  if (raw?.kind === 'once') {
    const at = asNumber(raw.at)
    if (at !== undefined) return { kind: 'once', at }
  }
  const days =
    raw?.kind === 'daily'
      ? EVERY_DAY
      : raw?.kind === 'weekdays'
        ? EVERY_DAY.slice(0, 5)
        : raw?.kind === 'weekly'
          ? EVERY_DAY.filter((day) => asList(raw.days).includes(DAYS[day]))
          : []
  const times = asList(raw?.times).filter((time): time is string => typeof time === 'string')
  if (days.length === 0 || times.length === 0) return { kind: 'custom' }
  return { kind: 'days', days, times, timezone: asText(raw?.timezone) ?? 'UTC' }
}

function readLast(value: unknown): Schedule['last'] {
  const raw = asRecord(value)
  const status = asText(raw?.status)
  if (!status) return undefined
  return {
    status,
    error: asText(raw?.error),
    quiet: raw?.quiet === true,
    nothingToDo: raw?.nothing_to_do === true,
    reason: asText(raw?.reason),
    chat: asText(raw?.session_id),
    previousChat: asText(raw?.previous_session_id),
    webhook: raw?.webhook === true,
  }
}

function readWaiting(value: unknown): Waiting | undefined {
  const raw = asRecord(value)
  if (!raw) return undefined
  return {
    reason: asText(raw.reason) ?? '',
    until: asNumber(raw.until),
    named: raw.provider_named === true,
    passed: asNumber(raw.passed) ?? 0,
    started: asText(raw.run_id) !== undefined,
  }
}

const readTiming = (row: Json, expression: string): Timing => ({
  expression,
  timezone: asText(row.timezone) ?? 'UTC',
  cadence: readCadence(row.description),
  nextAt: asNumber(row.next_at),
})

/**
 * When the reminders agents set with `harness::observe` on `cron::on-tick`
 * run, by the id of their observer.
 */
export function readReminderTimings(answer: unknown): ReadonlyMap<string, Timing> {
  return new Map(
    asList(asRecord(answer)?.schedules).flatMap((entry) => {
      const row = asRecord(entry)
      const id = asText(row?.id)
      const expression = asText(row?.expression)
      return row && id && expression && row.origin === 'chat' ? [[id, readTiming(row, expression)] as const] : []
    }),
  )
}

/** The saved schedules of a `cron::schedules::list` answer, the next to run first. */
export function readSchedules(answer: unknown): Schedule[] {
  const stopped = asRecord(answer)?.store === 'none'
  return asList(asRecord(answer)?.schedules).flatMap((entry) => {
    const row = asRecord(entry)
    const id = asText(row?.id)
    const expression = asText(row?.expression)
    const broken = asText(row?.broken)
    if (!row || !id || (!expression && !broken) || row.origin !== 'saved') return []
    const agent = asRecord(asRecord(row.target)?.agent)
    return [
      {
        id,
        revision: asNumber(row.revision),
        webhook: asRecord(row.webhook) as Webhook | undefined,
        name: asText(row.name) ?? 'Untitled schedule',
        ...readTiming(row, expression ?? ''),
        enabled: row.enabled === true,
        stopped,
        waiting: readWaiting(row.waiting),
        endsAt: asNumber(row.expires_at),
        running: asNumber(row.running) ?? 0,
        runningIds: asList(row.running_ids).filter((id): id is string => typeof id === 'string'),
        last: readLast(row.last),
        chat: asText(agent?.chat) ?? asText(agent?.session_id),
        chatChosen: asText(agent?.session_id) !== undefined,
        freshSession: agent?.each_run === 'fresh_session',
        fires: asNumber(row.fires) ?? 0,
        functionId: asText(asRecord(row.target)?.function_id),
        broken,
      },
    ]
  })
}

/** Whether schedules can be saved: the state worker answers, is starting, or is not there. */
export type Store = 'ready' | 'starting' | 'none'

/** The saved schedules with what they are kept in. `durable: false`: they end with the state worker. */
export function readSaved(answer: unknown): { schedules: Schedule[]; store: Store; durable: boolean } {
  const raw = asRecord(answer)
  const store = raw?.store === 'none' || raw?.store === 'starting' ? raw.store : 'ready'
  return { schedules: readSchedules(answer), store, durable: raw?.durable !== false }
}

/** The timezone of this browser. */
export const viewerTimezone = (): string => Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC'

/** `UTC`, `GMT+9`, `PDT`: a timezone in short, as it is called at `at`. */
export function zoneLabel(timezone: string, at: number): string {
  if (timezone === 'UTC' || timezone === 'Etc/UTC') return 'UTC'
  try {
    const parts = new Intl.DateTimeFormat('en-US', { timeZone: timezone, timeZoneName: 'short' }).formatToParts(at)
    return parts.find((part) => part.type === 'timeZoneName')?.value ?? timezone
  } catch {
    return timezone
  }
}

/** `09:00` as the person reads times. */
function clockTime(time: string): string {
  const [hour, minute, second] = time.split(':').map(Number)
  const at = new Date(2000, 0, 1, hour, minute, second ?? 0)
  const shown = formatDateTime(at, {
    date: false,
    time: { hour: '2-digit', minute: '2-digit', ...(second === undefined ? {} : { second: '2-digit' }) },
  })
  return shown || time
}

function daysLabel(days: readonly number[]): string {
  const key = days.join('')
  if (key === '0123456') return 'Daily'
  if (key === '01234') return 'Weekdays'
  return days.map((day) => DAYS[day]).join(', ')
}

/** `Every 30 min`, `Every 2 h`, `Every 45 sec`: a length in its largest whole unit. */
function everyLabel(ms: number): string {
  const seconds = ms / 1000
  if (seconds % 86_400 === 0) return seconds === 86_400 ? 'Every day' : `Every ${seconds / 86_400} days`
  if (seconds % 3600 === 0) return seconds === 3600 ? 'Every hour' : `Every ${seconds / 3600} h`
  if (seconds % 60 === 0) return seconds === 60 ? 'Every minute' : `Every ${seconds / 60} min`
  return seconds === 1 ? 'Every second' : `Every ${seconds} sec`
}

/**
 * When it runs: `Every 30 min`, `Weekdays at 09:00`, `Once, 24 Dec 2026, 16:00`.
 * A timezone is named only where it is not the reader's.
 */
export function cadenceLabel(timing: Timing, viewer: string, now: number): string {
  const { cadence } = timing
  const zone = (timezone: string) => (timezone === viewer ? '' : ` ${zoneLabel(timezone, timing.nextAt ?? now)}`)
  switch (cadence.kind) {
    case 'every':
      return everyLabel(cadence.everyMs)
    case 'once':
      return `Once, ${formatDateTime(cadence.at, { date: { dateStyle: 'medium' }, time: { timeStyle: 'short' } })}`
    case 'days':
      return `${daysLabel(cadence.days)} at ${cadence.times.map(clockTime).join(', ')}${zone(cadence.timezone)}`
    case 'custom':
      return `${timing.expression}${zone(timing.timezone)}`
  }
}

/** `in under a minute`, `in 12m`, `in 3h`, `in 5d`. */
export function untilRun(at: number, now: number): string {
  const minutes = Math.ceil((at - now) / 60_000)
  if (minutes < 2) return 'in under a minute'
  if (minutes < 60) return `in ${minutes}m`
  const hours = Math.round(minutes / 60)
  return hours < 24 ? `in ${hours}h` : `in ${Math.round(hours / 24)}d`
}

/** `15:00`, or `Tue, 29 Dec, 15:00` when that is not today. */
function momentLabel(at: number, now: number): string {
  const time = { hour: '2-digit', minute: '2-digit' } as const
  const today = new Date(at).toDateString() === new Date(now).toDateString()
  return formatDateTime(at, { date: today ? false : { weekday: 'short', day: 'numeric', month: 'short' }, time })
}

/** When a wait is over, epoch ms, where somebody knows. */
const backAt = ({ until, named, started }: Waiting): number | undefined => (named || started ? until : undefined)

const WAITS_FOR: Record<string, string> = {
  answer: 'Waits until the question in its chat is answered',
  limit: 'Waits for the limit',
  provider_away: 'Waits for its provider',
  signed_out: 'Waits until somebody signs in',
}

/** `Waits for the limit, goes on at 15:00`. */
export function waitLabel(waiting: Waiting, now: number, endsAt = Number.POSITIVE_INFINITY): string {
  const what = WAITS_FOR[waiting.reason] ?? 'Waits for its model'
  // Another try is no help there, and a time would only promise one.
  if (waiting.reason === 'signed_out' || waiting.reason === 'answer') return what
  const goesOn = waiting.named ? 'goes on' : 'tries again'
  const at = backAt(waiting)
  if (at === undefined) return `${what}, tries again by itself`
  if (at >= endsAt && !waiting.started) return `${what}, and ends before it is back`
  return at <= now ? `${what}, ${goesOn} in a moment` : `${what}, ${goesOn} at ${momentLabel(at, now)}`
}

/** An empty run uses no chat. Its predecessor may have made one. */
export function chatToOpen(schedule: Schedule): string | undefined {
  if (schedule.chatChosen) return schedule.chat
  if (schedule.functionId || !schedule.fires) return undefined
  const current = schedule.runningIds.at(-1)
  if (current) return schedule.chat ?? `cron-${schedule.id}-${current}`
  const { last } = schedule
  if (!last?.nothingToDo) return schedule.chat ?? last?.chat
  // A change of harness may have given it another chat of its own.
  return schedule.chat && schedule.chat !== last.previousChat ? undefined : last.previousChat
}

/** Whether a run is at work, and not waiting for its model. */
export const works = ({ running, waiting }: Schedule): boolean => running > 0 && !waiting?.started

export const canRun = (schedule: Schedule): boolean => !works(schedule) && schedule.waiting?.reason !== 'answer'

/** What the button that starts a run says; with a `name`, to who cannot see the row. */
export function runLabel({ waiting }: Schedule, name?: string): string {
  const what = name ? ` ${name}` : ''
  if (waiting?.reason === 'answer') return `Run${what} now`
  if (waiting?.started) return `Try${what} again now`
  return `Run${what} now${waiting ? ' anyway' : ''}`
}

/** When it runs next, epoch ms: a time that passes while it waits starts nothing. */
export const nextOf = (schedule: Schedule): number | undefined => {
  // Without the state worker nothing runs, and its row says so.
  if (!schedule.enabled || schedule.stopped) return undefined
  if (!schedule.waiting) return schedule.nextAt
  const at = backAt(schedule.waiting)
  // One that ends before that runs no more.
  const endsAt = schedule.waiting.started ? undefined : schedule.endsAt
  return at !== undefined && at < (endsAt ?? Number.POSITIVE_INFINITY) ? at : undefined
}

/** A schedule's second line: when it runs, and what comes next. */
export function scheduleLine(schedule: Schedule, viewer: string, now: number): string {
  const cadence = cadenceLabel(schedule, viewer, now)
  if (!schedule.enabled) return `${cadence} · paused`
  if (schedule.stopped) return `${cadence} · waits for the state worker`
  // First: it is the news, and a narrow panel cuts the end off.
  if (schedule.waiting) return `${waitLabel(schedule.waiting, now, schedule.endsAt)} · ${cadence}`
  return schedule.nextAt === undefined
    ? `${cadence} · no more runs`
    : `${cadence} · next ${untilRun(schedule.nextAt, now)}`
}

/** Whether a run did not do its work. */
export const wentWrong = (status: string | undefined): boolean =>
  status === 'failed' || status === 'blocked' || status === 'interrupted'

const RUN_WORDS: Record<string, string> = {
  running: 'Running now',
  ok: 'Last run went well',
  failed: 'Last run failed',
  blocked: 'Last run was blocked',
  interrupted: 'Last run was interrupted',
  skipped: 'Last run was skipped',
  missed: 'Last run was missed',
}

/** How it is doing, in words: what the dot on its icon shows. */
export function runWords(schedule: Schedule): string {
  if (works(schedule)) return RUN_WORDS.running
  if (schedule.waiting) {
    const { passed, reason, started } = schedule.waiting
    if (reason === 'answer') return 'Its message goes when the last question or approval is settled'
    if (started) {
      return reason === 'signed_out'
        ? 'Sign in to its provider, and its run goes on by itself'
        : 'Its run goes on by itself when its model can work again'
    }
    return `${passed === 1 ? 'One time has' : `${passed} times have`} passed; it runs once when its model can work again`
  }
  if (!schedule.last) return 'Has not run yet'
  const { status, error, quiet, nothingToDo, reason } = schedule.last
  if (nothingToDo) return reason ? `Nothing to do: ${reason}` : 'Nothing to do'
  const words = quiet ? 'Last run had nothing to report' : (RUN_WORDS[status] ?? `Last run: ${status}`)
  return error ? `${words}: ${error}` : words
}
