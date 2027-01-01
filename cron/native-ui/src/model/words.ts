/** What the app calls things: a schedule, when it fires, what it calls, how a run went. */

import type { MarkState, Tone } from '@iii-dev/native-ui'
import type { Asker, Run, RunStatus, Schedule } from './api'
import {
  type Clock,
  clockTime,
  count,
  dateText,
  listText,
  spanText,
  WEEKDAY_NAMES,
  WEEKDAYS,
  whenText,
  zoneText,
} from './time'

/** Fires more than once a minute: shown as one live row, never fire by fire. */
export const isDense = (s: Schedule): boolean => s.perDay > 1440
/**
 * Fires every hour or more often: it starts with everything else that starts
 * on the hour, so "together" says nothing about it.
 */
export const isFrequent = (s: Schedule): boolean => s.perDay >= 24

export function nameOf(s: Schedule): string {
  if (s.name) return s.name
  if (s.target?.kind === 'function') return s.target.fn
  return s.origin === 'chat' ? 'A chat’s schedule' : 'Unnamed schedule'
}

/** Whether its fires run, in a word or two. */
export function stateOf(s: Schedule): string {
  if (s.broken) return 'Can’t run'
  if (!s.enabled) return s.origin === 'saved' ? 'Paused' : 'Its worker is away'
  if (s.saved?.running.length) return 'Running'
  return s.nextAt === null && !s.saved?.skip ? 'Ended' : 'Active'
}

export function ownerOf(s: Schedule): string {
  const { kind, name } = s.owner
  if (kind === 'worker') return name ? `${name} worker` : 'A worker'
  if (kind === 'chat') return name ? `Chat ${name}` : 'A chat'
  return kind === 'agent' ? 'Made by an agent' : 'Made by hand'
}

/** What a fire does, in a few words: a function's id, the agent it runs, or the chat it notifies. */
export function doesOf(s: Schedule): string {
  if (s.target?.kind === 'function') return s.target.fn
  if (s.target?.kind === 'agent') return s.target.sessionId ? 'runs an agent in its chat' : 'runs an agent'
  return s.owner.name ? `notifies the chat ${s.owner.name}` : 'notifies its chat'
}

/** `Weekdays`, `Every day`, `Mondays`, `Mon, Wed and Fri`. Days count from Monday, 0. */
export function daysText(days: readonly number[]): string {
  const key = days.join('')
  if (key === '0123456') return 'Every day'
  if (key === '01234') return 'Weekdays'
  if (key === '56') return 'Weekends'
  if (days.length === 1) return `${WEEKDAY_NAMES[days[0]]}s`
  return listText(days.map((d) => WEEKDAYS[d]))
}

/** `every 15 minutes`, `every hour`; null when it is not a whole length. */
export function everyText(ms: number): string | null {
  const span = spanText(ms)
  return span && `Every ${span.replace(/^1 /, '')}`
}

const elsewhere = (timezone: string, clock: Clock) => (timezone === clock.timezone ? '' : ` in ${zoneText(timezone)}`)

/** When it fires, in full: `Every 15 minutes`, `Weekdays at 17:30`, `Once, today at 16:00`. */
export function cadenceOf(s: Schedule, clock: Clock, now: number): string {
  const c = s.cadence
  const raw = s.timezone === clock.timezone ? s.expression : `${s.expression} ${s.timezone}`
  if (c.kind === 'every') return everyText(c.everyMs) ?? raw
  if (c.kind === 'once') {
    const when = whenText(clock, c.at, now)
    return `Once, ${/^(To|Yes)/.test(when) ? when[0].toLowerCase() + when.slice(1) : when}`
  }
  if (c.kind === 'custom') return raw
  const { days, times } = c
  const zone = elsewhere(c.timezone, clock)
  if (times.length <= 3) return `${daysText(days)} at ${listText(times)}${zone}`
  return `${daysText(days)}, ${times.length} times from ${times[0]} to ${times[times.length - 1]}${zone}`
}

/** The same beside a time of day, which need not be said twice: `Weekdays`, `Once`, `Every 6 hours`. */
export function cadenceBeside(s: Schedule, clock: Clock, now: number): string {
  const c = s.cadence
  if (c.kind === 'once') return 'Once'
  if (c.kind === 'days' && c.times.length === 1 && c.timezone === clock.timezone) return daysText(c.days)
  return cadenceOf(s, clock, now)
}

/** A row's second line: when, and what it does (or whose it is, when its name is the function's). */
export function detailOf(s: Schedule, clock: Clock, now: number): string {
  const does = doesOf(s)
  return `${cadenceBeside(s, clock, now)} · ${does === nameOf(s) ? ownerOf(s) : does}`
}

// ── Runs ────────────────────────────────────────────────────────────────────

/** It ran, or should have, and did not do its work. */
export const isBad = (status: RunStatus): boolean =>
  status === 'failed' || status === 'blocked' || status === 'interrupted'

const WENT: Record<RunStatus, string> = {
  running: 'Running',
  ok: 'Passed',
  failed: 'Failed',
  blocked: 'Blocked',
  interrupted: 'Interrupted',
  skipped: 'Skipped',
  missed: 'Missed',
  sent: 'Sent',
}
export const wentText = (run: Run): string =>
  run.onRequest
    ? skippedText(run.skippedBy)
    : run.count > 1
      ? `${WENT[run.status]} ${run.count} times`
      : WENT[run.status]

/** Of a time somebody asked to skip, never of one the run before was still going at. */
export const skippedText = (by: Asker | null): string => (by?.agent ? 'Skipped by an agent' : 'Skipped on request')

/** The catalogue's mark has no state for `blocked` or `interrupted`: they did not do their work, so they are drawn as failed. */
export const markOf = (status: RunStatus): MarkState =>
  isBad(status)
    ? 'failed'
    : status === 'running'
      ? 'running'
      : status === 'skipped' || status === 'missed'
        ? 'missed'
        : 'ok'

export const toneOf = (status: RunStatus): Tone =>
  isBad(status) ? 'danger' : status === 'ok' ? 'success' : status === 'running' ? 'accent' : 'muted'

const sentence = (text: string) => text.charAt(0).toUpperCase() + text.slice(1).replace(/\.$/, '')

/** Why it went wrong, or who asked to skip it, is still to be read. */
export const isUntold = (run: Run): boolean => run.brief && (isBad(run.status) || run.onRequest)

/** Why a run did not go well, or how it went, in a sentence or two. */
export function noteOf(run: Run, clock: Clock): string {
  if (run.webhook) {
    if (run.status === 'skipped') return 'From a webhook. Nothing was called.'
    if (run.status === 'ok' && !run.quiet) return 'From a webhook.'
    return `From a webhook. ${noteOf({ ...run, webhook: false }, clock)}`
  }
  const times =
    run.count > 1 && run.until !== null ? ` (${count(run.count, 'time')}, until ${stamp(clock, run.until)})` : ''
  if (isUntold(run) && !run.error) return run.onRequest ? 'Reading who asked…' : 'Reading why…'
  if (run.onRequest) {
    const { agent, name } = run.skippedBy ?? { agent: false, name: '' }
    return `${agent ? 'An agent' : name || 'Somebody'} asked for it not to run. Nothing was called.`
  }
  switch (run.status) {
    case 'blocked':
      return `This call is not allowed: ${(run.error ?? 'the harness refused it').replace(/\.$/, '')}. Nothing was called.`
    case 'interrupted':
      return `${sentence(run.error ?? 'the engine or the cron worker stopped before the answer')}. It may have done its work or not, and is not run again by itself.`
    case 'skipped':
      return run.error ?? `The run before it was still going${times}.`
    case 'missed':
      return run.error ?? `The computer, the engine or the cron worker was off${times}.`
    case 'failed':
      return run.error ?? 'It answered with an error and no reason.'
    case 'running':
      return 'Waiting for its answer.'
    case 'sent':
      return 'The tick went out. Whoever listens does not say how it went.'
    default: {
      if (run.nothingToDo) return run.reason ? `Nothing to do: ${run.reason.replace(/\.$/, '')}.` : 'Nothing to do.'
      if (run.quiet) return 'It found nothing to report.'
      const late =
        run.scheduledAt !== null && run.startedAt !== null ? Math.max(0, run.startedAt - run.scheduledAt) : null
      if (run.late) return 'Run once for the times missed while this was off.'
      if (late === null) return 'Asked for by hand.'
      return late < 1000 ? `Started ${late} ms after its time.` : `Started ${Math.round(late / 1000)} s after its time.`
    }
  }
}

/** `11:30`, or `18 Dec at 11:30` when it was not on the clock's today. */
export function stamp(clock: Clock, at: number, now: number = clock.now): string {
  const when = whenText(clock, at, now)
  return when.startsWith('Today at ') ? clockTime(clock, at) : `${dateText(clock, at, now)} at ${clockTime(clock, at)}`
}

// ── Errors ──────────────────────────────────────────────────────────────────

const CODES: Record<string, string> = {
  STORE_UNAVAILABLE: 'Schedules can’t be saved now: the state worker does not answer',
  SCHEDULE_NOT_FOUND: 'This schedule is gone',
  REVISION_CONFLICT: 'It changed meanwhile. Look at it again and repeat the change',
  ALREADY_RUNNING: 'It is still running',
  TOO_LATE: 'Its time has come already',
  TOO_MANY_SCHEDULES: 'There are already as many schedules as the cron worker keeps',
  INVALID_TIMEZONE: 'The engine does not know this time zone',
  INVALID_CRON_EXPRESSION: 'This is not a cron expression',
  NO_FUTURE_FIRE: 'It would never run again: this time has passed',
  OUTCOME_UNKNOWN: 'The engine did not say whether it was done. Look before you ask again',
  ALREADY_EXISTS: 'There is a schedule with this id already',
  function_not_found: 'The cron worker on this engine is older than this app',
  timeout: 'The engine did not answer in time',
}

/** The code of an error: its own, or one the message names. */
export function codeOf(error: unknown): string {
  const e = error as { code?: unknown; message?: unknown } | null
  const code = typeof e?.code === 'string' ? e.code : ''
  if (code && code !== 'invocation_failed') return code
  const message = typeof e?.message === 'string' ? e.message : ''
  return /\b([A-Z][A-Z_]{3,})\b/.exec(message)?.[1] ?? code
}

/** Whether the answer was lost: what was asked may have been done. */
export const mayBeDone = (error: unknown): boolean => ['OUTCOME_UNKNOWN', 'timeout'].includes(codeOf(error))

/**
 * Why a saved record is no schedule, as a person reads it: `broken` is the
 * worker's reader speaking, which names fields and types.
 */
export function brokenText(said: string): { short: string; long: string } {
  const field = /unknown field `([^`]+)`/.exec(said)?.[1]
  if (field)
    return {
      short: 'its record has a field this cron worker does not know',
      long: `Its record has a field this cron worker does not know, “${field}”: a newer version of the cron worker may have written it.`,
    }
  const missing = /missing field `([^`]+)`/.exec(said)?.[1]
  if (missing)
    return {
      short: 'its record is missing a part',
      long: `Its record has no “${missing}”, which every schedule has: something other than this cron worker wrote it.`,
    }
  const variant = /unknown variant `([^`]+)`/.exec(said)?.[1]
  if (variant)
    return {
      short: 'its record says something this cron worker does not know',
      long: `Its record says “${variant}”, which this cron worker does not know: a newer version may have written it.`,
    }
  return {
    short: 'this cron worker can’t read its record',
    long: 'This cron worker can’t read its record: something other than it wrote it, or a newer version did.',
  }
}

/** An error as a person reads it: the codes this app knows in its words, the others as they came. */
export function why(error: unknown): string {
  const e = error as { code?: unknown; message?: unknown } | null
  const code = typeof e?.code === 'string' ? e.code : ''
  const message = typeof e?.message === 'string' && e.message ? e.message : String(error)
  const known = CODES[code] ?? Object.entries(CODES).find(([c]) => c === c.toUpperCase() && message.includes(c))?.[1]
  return known ?? message.replace(/\.$/, '')
}
