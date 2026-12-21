/**
 * Acme's schedules, as the cron worker answers them, for the tests of the
 * data layer: the board's nine, on Friday 18 December 2026 at 14:26:48 in
 * São Paulo. The fires are worked out here from each schedule's times of
 * day, so a test never repeats the code it checks.
 */
import { type Listing, readFires, readListing, type Window } from '../src/model/api'
import { DAY, HOUR, MINUTE, SECOND } from '../src/model/time'

type Json = Record<string, unknown>

export const SAO_PAULO = 'America/Sao_Paulo'
/** São Paulo is three hours behind UTC, all year. */
const OFFSET = -3 * HOUR
/** The instant of a time on São Paulo's clock: day 0 is Friday 18 December 2026. */
export const at = (day: number, hour = 0, minute = 0, second = 0): number =>
  Date.UTC(2026, 11, 18 + day, hour, minute, second) - OFFSET
export const NOW = at(0, 14, 26, 48)

export const clockOf = (timezone = SAO_PAULO, seconds = OFFSET / SECOND): Json => ({
  timezone,
  now: NOW,
  offsets: [{ from: NOW - 35 * DAY, seconds }],
})

export interface Job {
  row: Json
  /** Hours of the day it fires at, and the weekdays (0 is Monday); or a constant interval. */
  hours?: number[]
  days?: number[]
  every?: number
  once?: number
}

const daily = (times: string[], timezone = SAO_PAULO) => ({ kind: 'daily', times, timezone })
const code = (
  id: string,
  worker: string,
  fn: string,
  expression: string,
  per_day: number,
  description: Json,
): Json => ({
  id,
  origin: 'code',
  name: fn,
  owner: { kind: 'worker', name: worker },
  target: { function_id: fn, namespace: 'default' },
  expression,
  timezone: 'UTC',
  description,
  per_day,
  enabled: true,
  since: at(-3),
  fires: 10,
  failed: 0,
  dropped: 0,
  filtered: false,
})
export const savedRow = (
  id: string,
  name: string,
  expression: string,
  per_day: number,
  description: Json,
  more: Json = {},
): Json => ({
  id,
  origin: 'saved',
  name,
  owner: { kind: 'person' },
  target: { function_id: `${id}::run`, namespace: 'default' },
  expression,
  timezone: SAO_PAULO,
  description,
  per_day,
  enabled: true,
  since: at(-30),
  fires: 48,
  failed: 1,
  dropped: 0,
  filtered: false,
  revision: 3,
  fired: 48,
  missed: 'skip',
  overlap: 'queue',
  timeout_ms: 10 * MINUTE,
  created_by: 'app',
  created_at: at(-30),
  updated_at: at(-30),
  running: 0,
  ...more,
})

const WORKDAYS = [0, 1, 2, 3, 4]

export const JOBS: Record<string, Job> = {
  poll: {
    row: code('poll', 'payments', 'payments::poll', '*/10 * * * * *', 8640, {
      kind: 'every',
      every_ms: 10 * SECOND,
      phase_ms: 0,
    }),
    every: 10 * SECOND,
  },
  inventory: {
    row: savedRow('inventory', 'Sync inventory', '0 */15 * * * *', 96, {
      kind: 'every',
      every_ms: 15 * MINUTE,
      phase_ms: 0,
    }),
    every: 15 * MINUTE,
  },
  backup: {
    row: savedRow('backup', 'Back up Postgres', '0 0 3,9,15,21 * * *', 4, {
      kind: 'every',
      every_ms: 6 * HOUR,
      phase_ms: 0,
    }),
    hours: [3, 9, 15, 21],
  },
  cleanup: {
    row: savedRow('cleanup', 'Nightly cleanup', '0 0 3 * * *', 1, daily(['03:00'])),
    hours: [3],
  },
  digest: {
    row: savedRow(
      'digest',
      'Summarise open PRs',
      '0 0 9 * * Mon-Fri',
      1,
      { kind: 'weekdays', times: ['09:00'], timezone: SAO_PAULO },
      { target: { agent: { session_id: null } } },
    ),
    hours: [9],
    days: WORKDAYS,
  },
  invoices: {
    row: code('invoices', 'billing', 'billing::run', '0 30 20 * * Mon-Fri', 1, {
      kind: 'weekdays',
      times: ['17:30'],
      timezone: SAO_PAULO,
    }),
    hours: [17.5],
    days: WORKDAYS,
  },
  freeze: {
    row: {
      ...code('freeze', '', '', '0 0 19 18 12 * 2026', 1, { kind: 'once', at: at(0, 16) }),
      origin: 'chat',
      name: 'Release freeze reminder',
      owner: { kind: 'chat', name: 'Release 2.4', session_id: 's-release' },
      target: undefined,
    },
    once: at(0, 16),
  },
  certs: {
    row: code('certs', 'certs', 'certs::check', '0 0 11 * * Mon', 1, {
      kind: 'weekly',
      days: ['Mon'],
      times: ['08:00'],
      timezone: SAO_PAULO,
    }),
    hours: [8],
    days: [0],
  },
  sweep: {
    row: code('sweep', 'harness', 'harness::sweep-pending', '0 0 0 * * *', 1, daily(['21:00'])),
    hours: [21],
  },
}

/** Every fire of a job from `from` (included) to `to` (not). */
export function firesOf(job: Job, from: number, to: number): number[] {
  if (job.once !== undefined) return job.once >= from && job.once < to ? [job.once] : []
  const out: number[] = []
  if (job.every) {
    for (let t = Math.ceil(from / job.every) * job.every; t < to; t += job.every) out.push(t)
    return out
  }
  // Day 0 is a Friday: 4, counting from Monday.
  for (let d = Math.floor((from - at(0)) / DAY); at(d) < to; d++) {
    if (job.days && !job.days.includes((((4 + d) % 7) + 7) % 7)) continue
    for (const h of job.hours ?? []) {
      const t = at(d) + h * HOUR
      if (t >= from && t < to) out.push(t)
    }
  }
  return out
}

export const ALL = Object.keys(JOBS)

export function rows(ids: readonly string[] = ALL, now = NOW, jobs = JOBS): Json[] {
  return ids.map((id) => {
    const { row, ...job } = jobs[id]
    const next_at = row.enabled === false ? undefined : firesOf({ row, ...job }, now + 1, now + 40 * DAY).at(0)
    return { ...row, ...(next_at === undefined ? {} : { next_at }) }
  })
}

export const listing = (ids?: readonly string[], now = NOW, more: Json = {}): Listing =>
  readListing({ store: 'ready', durable: true, clock: clockOf(), schedules: rows(ids, now), ...more })

/** `cron::schedules::fires`, with `marks` (the worker's `runs`) per schedule. */
export function firesAnswer(
  from: number,
  to: number,
  max = 400,
  ids: readonly string[] = ALL,
  marks: Record<string, Json[]> = {},
  jobs = JOBS,
): Json {
  return {
    clock: clockOf(),
    schedules: ids.map((id) => {
      const fires = firesOf(jobs[id], from, to)
      const runs = marks[id] ? { runs: marks[id] } : {}
      return fires.length > max
        ? {
            id,
            band: {
              every_ms: jobs[id].every ?? (to - from) / fires.length,
              count: fires.length,
              spans: [{ from: fires[0], to: fires[fires.length - 1] }],
            },
            ...runs,
          }
        : { id, fires, ...runs }
    }),
  }
}

export const windowOf = (
  from: number,
  to: number,
  max?: number,
  ids?: readonly string[],
  marks?: Record<string, Json[]>,
): Window => readFires(firesAnswer(from, to, max, ids, marks), from, to)
