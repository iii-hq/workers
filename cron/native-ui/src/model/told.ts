/**
 * What the calls of a conversation said of schedules, and what the Chat's message shows of one: the line of its runs
 * and two sentences. Pure: no `iii`. What it calls a function with, and what it asks an agent, are never in it.
 */

import type { MessageCall, StepState } from '@iii-dev/native-ui'
import { type Fires, type Json, type Mark, obj, readSchedule, type Schedule } from './api'
import { countIn, nextOf, skipOf } from './fires'
import { type Clock, clockTime, DAY, HOUR, midnight, parts, UTC, WEEKDAYS, whenText } from './time'
import { cadenceOf, isBad, isDense, nameOf } from './words'

const ROW = [
  'id',
  'origin',
  'name',
  'expression',
  'timezone',
  'description',
  'per_day',
  'enabled',
  'next_at',
  'since',
  'ends_at',
  'filtered',
  'broken',
  'revision',
  'skipped_at',
  'max_fires',
  'fired',
]

/** A schedule's row as a call answered it, without what it is called with. */
export type Told = { row: { id: string } & Record<string, never> }

/** Of the answer of a call that makes or changes a schedule. */
export function toldBy({ output }: Pick<MessageCall, 'output'>): Told | null {
  const row = obj(obj(output)?.schedule)
  if (!row || !readSchedule(row)) return null
  const said: Json = Object.fromEntries(ROW.flatMap((k) => (row[k] === undefined ? [] : [[k, row[k]]])))
  const fn = obj(row.target)?.function_id
  if (typeof fn === 'string') said.target = { function_id: fn }
  return { row: said as Told['row'] }
}

/** Each schedule once, in the order they came, as the last call about it left it. */
export const latest = (told: readonly Told[]): Schedule[] =>
  [...new Map(told.map((t) => [t.row.id, t])).values()].flatMap((t) => readSchedule(t.row) ?? [])

/** `every 2 hours` in the middle of a sentence; a day keeps its capital. */
const inside = (text: string): string =>
  /^(Every|Week|Once|Today|Tomorrow)/.test(text) ? text[0].toLowerCase() + text.slice(1) : text

/** `Check the stock, every 2 hours`. */
export function titleOf(s: Schedule, clock: Clock, now: number): string {
  const [name, when] = [nameOf(s), inside(cadenceOf(s, clock, now))]
  return name.toLowerCase().includes(when.toLowerCase()) ? name : `${name}, ${when}`
}

/** The schedules in words: what is found, copied and read aloud, whenever that is. */
export const words = (told: readonly Told[]): string =>
  latest(told)
    .map((s) => `${titleOf(s, UTC, 0)}${s.cadence.kind === 'once' ? ' UTC' : ''}${s.enabled ? '' : ': paused'}`)
    .join('\n')

/** Seldom enough that a week says more than a day. */
const isDaily = (s: Schedule): boolean => s.perDay <= 2
/** What has to be read around `now` for its line. */
export const around = (s: Schedule, now: number): { from: number; to: number } => ({
  from: now - 26 * HOUR,
  to: now + (isDaily(s) ? 8 * DAY : 26 * HOUR),
})

export interface Line {
  items: { state: StepState; label?: string }[]
  axis: string[] | null
}

/** More than this in a day are told by the hour. */
const MOST = 48

const wentAs = (m: Mark): StepState =>
  isBad(m.status) || m.status === 'missed'
    ? 'failed'
    : m.status === 'running'
      ? 'active'
      : m.status === 'skipped'
        ? 'skipped'
        : 'done'
const WORST: StepState[] = ['failed', 'active', 'pending', 'skipped', 'done']

/**
 * The runs of its day, one each: those that were, how each went, and those to come. Of one that runs twice a day at
 * most, the days of a week; of one that runs all the time, the hours. `named`: how many have a word of their own under
 * them, with more the line has the hours. Null when there is nothing to put on a line.
 */
export function lineOf(s: Schedule, f: Fires | undefined, clock: Clock, now: number, named: number): Line | null {
  if (!f || !s.enabled || isDense(s)) return null
  const skip = skipOf(s, now)
  const during = (from: number, to: number): StepState | null => {
    const a = Math.max(from, s.since)
    if (!countIn(f, a, to) && !(skip && skip.at >= a && skip.at < to)) return null
    const marks = f.marks.filter((m) => m.at < to && (m.until ?? m.at) >= a)
    const states = marks.map(wentAs)
    if (countIn(f, Math.max(a, now + 1), to)) states.push('pending')
    else if (skip && skip.at >= a && skip.at < to) states.push('skipped')
    if (countIn(f, a, Math.min(to, now + 1)) > marks.length) states.push('done')
    return WORST.find((w) => states.includes(w)) ?? 'done'
  }
  const today = midnight(clock, now)
  if (isDaily(s)) {
    const days = Array.from({ length: 7 }, (_, d) => {
      const from = midnight(clock, now, d)
      const state = during(from, midnight(clock, now, d + 1))
      return state ? [{ state, label: d ? WEEKDAYS[parts(clock, from).weekday] : 'Today' }] : []
    }).flat()
    return days.length > 1 ? { items: days, axis: null } : null
  }
  // One made today has its first day from then on.
  const from = s.since > today ? Math.floor(s.since / HOUR) * HOUR : today
  const to = from + DAY
  const hours = (step: number) =>
    Array.from({ length: 24 / step + 1 }, (_, i) =>
      from === today && i === 24 / step ? '24:00' : clockTime(clock, from + i * step * HOUR),
    )
  const day = hours(named > 5 ? 6 : 12)
  if (f.band || countIn(f, from, to) > MOST) {
    const items = Array.from({ length: 24 }, (_, i) => during(from + i * HOUR, from + (i + 1) * HOUR))
    return { items: items.map((state) => ({ state: state ?? 'skipped' })), axis: day }
  }
  const fires = [...f.at, ...(skip ? [skip.at] : [])].filter((at) => at >= Math.max(from, s.since) && at < to)
  fires.sort((a, b) => a - b)
  const items = fires.map((at) => ({ state: during(at, at + 1) ?? 'pending', at }))
  if (items.length < 2) return null
  if (items.length <= named)
    return { items: items.map(({ state, at }) => ({ state, label: clockTime(clock, at) })), axis: null }
  const even = s.cadence.kind === 'every' && s.cadence.everyMs <= 4 * HOUR
  const some = [0, Math.floor(fires.length / 2), fires.length - 1].map((i) => clockTime(clock, fires[i]))
  return { items: items.map(({ state }) => ({ state })), axis: even ? day : some }
}

/** `Next one today at 16:00. 7 ran today, none failed`. */
export function standsOf(s: Schedule, f: Fires | undefined, clock: Clock, now: number): string {
  if (s.broken) return 'It can’t run'
  if (!s.enabled) return 'Paused'
  const skip = skipOf(s, now)
  const next = nextOf(s, f, now)
  const out: string[] = []
  if (skip) out.push(`Skips the one ${inside(whenText(clock, skip.at, now))}`)
  if (isDense(s)) out.push('It runs all the time')
  else if (next !== null) out.push(`Next one ${inside(whenText(clock, next, now))}`)
  else if (!skip) out.push('It has no more runs')
  const from = Math.max(midnight(clock, now), s.since)
  const past = f ? countIn(f, from, now + 1) : 0
  if (f && past && !isDense(s)) {
    const of = (test: (m: Mark) => boolean) =>
      f.marks.reduce((n, m) => (m.at >= from && m.at <= now && test(m) ? n + m.count : n), 0)
    const missed = of((m) => m.status === 'missed')
    const bad = of((m) => isBad(m.status))
    const ran = past - missed - of((m) => m.status === 'skipped')
    if (ran > 0) out.push(`${ran} ran today, ${bad || 'none'} failed${missed ? `, ${missed} missed` : ''}`)
    else if (missed) out.push(`${missed} missed today`)
  }
  return out.join('. ')
}
