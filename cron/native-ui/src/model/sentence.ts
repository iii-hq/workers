/**
 * A schedule as a sentence with gaps (C5): the form a person fills, the
 * parts it is drawn from, the expression it stands for, and the way back
 * from a schedule to its form. Only shapes that one expression can say are
 * written, and only shapes this file writes are read back: anything else
 * stays an expression, shown as it is.
 */

import type { SentencePart } from '@iii-dev/native-ui'
import type { Schedule } from './api'
import {
  type Clock,
  fields,
  HOUR,
  listText,
  MINUTE,
  MONTH_NAMES,
  parts,
  SECOND,
  spanText,
  two,
  WEEKDAY_NAMES,
  WEEKDAYS,
  zoneText,
} from './time'

export type Form =
  /** At a constant interval, ms. */
  | { kind: 'every'; every: number }
  /** On days of the week (0 is Monday, in order) at times of day (`09:00`, in order). */
  | { kind: 'days'; days: readonly number[]; times: readonly string[] }
  /** `2026-12-24`, `16:00`. */
  | { kind: 'once'; date: string; time: string }
  | { kind: 'expression'; expression: string }

export type Slot = 'every' | 'days' | 'date' | 'time' | 'zone' | 'expression'

export const EVERY_DAY = [0, 1, 2, 3, 4, 5, 6] as const
export const WORKDAYS = [0, 1, 2, 3, 4] as const

/** The intervals offered: each comes out even in a minute, an hour or a day. */
export const INTERVALS = [
  10 * SECOND,
  30 * SECOND,
  MINUTE,
  5 * MINUTE,
  10 * MINUTE,
  15 * MINUTE,
  30 * MINUTE,
  HOUR,
  2 * HOUR,
  3 * HOUR,
  6 * HOUR,
  12 * HOUR,
] as const

export const TIME = /^([01]\d|2[0-3]):([0-5]\d)$/
const DATE = /^(\d{4})-(\d{2})-(\d{2})$/

/** Names, never numbers: in the worker's dialect 1 is Sunday, where most people read Monday. */
export function weekdayField(days: readonly number[]): string {
  if (days.length === 7) return '*'
  const inARow = days.length > 2 && days.every((d, i) => i === 0 || d === days[i - 1] + 1)
  // A range may not go past Saturday: Sunday is the first day there.
  if (inARow && days[days.length - 1] < 6) return `${WEEKDAYS[days[0]]}-${WEEKDAYS[days[days.length - 1]]}`
  return days.map((d) => WEEKDAYS[d]).join(',')
}

const unique = (numbers: readonly number[]) => [...new Set(numbers)].sort((a, b) => a - b)

export type Written = { expression: string } | { error: string }

/** The expression that says what the form says, or why none does. */
export function expressionOf(form: Form): Written {
  switch (form.kind) {
    case 'expression': {
      const expression = form.expression.trim().replace(/\s+/g, ' ')
      return expression ? { expression } : { error: 'Write an expression' }
    }
    case 'every': {
      const { every } = form
      const steps = (n: number) => (n === 1 ? '*' : `*/${n}`)
      const [unit, of, name] =
        every % HOUR === 0
          ? [HOUR, 24, 'a day']
          : every % MINUTE === 0
            ? [MINUTE, 60, 'an hour']
            : [SECOND, 60, 'a minute']
      const n = every / unit
      if (!Number.isInteger(n) || n < 1 || n >= of || of % n) {
        return { error: `Every ${spanText(every) ?? 'fraction of a second'} does not come out even in ${name}` }
      }
      if (unit === HOUR) return { expression: `0 0 ${steps(n)} * * *` }
      return { expression: unit === MINUTE ? `0 ${steps(n)} * * * *` : `${steps(n)} * * * * *` }
    }
    case 'days': {
      const { days, times } = form
      if (!days.length) return { error: 'Choose a day' }
      const read = times.map((t) => TIME.exec(t))
      if (!read.length || read.some((m) => !m)) return { error: 'Choose a time' }
      const hours = unique(read.map((m) => Number(m?.[1])))
      const minutes = unique(read.map((m) => Number(m?.[2])))
      // An expression crosses its hours with its minutes: 09:00 and 17:30 would also run at 09:30 and 17:00.
      if (hours.length * minutes.length !== new Set(times).size) {
        return {
          error: `${listText(times)} need a schedule each: one can't have both without running at other times too`,
        }
      }
      return { expression: `0 ${minutes.join(',')} ${hours.join(',')} * * ${weekdayField(days)}` }
    }
    case 'once': {
      const date = DATE.exec(form.date)
      const time = TIME.exec(form.time)
      if (!date) return { error: 'Choose a date' }
      if (!time) return { error: 'Choose a time' }
      const [year, month, day] = date.slice(1).map(Number)
      const real = fields(Date.UTC(year, month - 1, day))
      if (real.month !== month || real.day !== day) return { error: 'There is no such date' }
      return { expression: `0 ${Number(time[2])} ${Number(time[1])} ${day} ${month} * ${year}` }
    }
  }
}

const EVERY = [
  [/^(?:\*|\*\/(\d+)) \* \* \* \* \*$/, SECOND, 60],
  [/^0 (?:\*|\*\/(\d+)) \* \* \* \*$/, MINUTE, 60],
  [/^0 0 (?:\*|\*\/(\d+)) \* \* \*$/, HOUR, 24],
] as const

/** A schedule's form and the timezone it is read in. A shape the sentence has no words for stays an expression. */
export function whenOf(
  s: Pick<Schedule, 'expression' | 'timezone' | 'cadence'>,
  clock: Clock,
): { form: Form; timezone: string } {
  for (const [shape, unit, of] of EVERY) {
    const m = shape.exec(s.expression)
    const n = m && Number(m[1] ?? 1)
    if (n && n < of && of % n === 0) return { form: { kind: 'every', every: n * unit }, timezone: s.timezone }
  }
  const c = s.cadence
  if (c.kind === 'days' && c.times.every((t) => TIME.test(t))) {
    const form: Form = { kind: 'days', days: c.days, times: c.times }
    if ('expression' in expressionOf(form)) return { form, timezone: c.timezone }
  }
  if (c.kind === 'once') {
    const p = parts(clock, c.at)
    if (p.second === 0) {
      return {
        form: {
          kind: 'once',
          date: `${p.year}-${two(p.month)}-${two(p.day)}`,
          time: `${two(p.hour)}:${two(p.minute)}`,
        },
        timezone: clock.timezone,
      }
    }
  }
  return { form: { kind: 'expression', expression: s.expression }, timezone: s.timezone }
}

/** What fills the gap of the days: `weekday`, `day`, `Monday`, `Mon, Wed and Fri`. */
export function dayWord(days: readonly number[]): string {
  const key = days.join('')
  if (key === '0123456') return 'day'
  if (key === '01234') return 'weekday'
  if (key === '56') return 'weekend day'
  return days.length === 1 ? WEEKDAY_NAMES[days[0]] : listText(days.map((d) => WEEKDAYS[d]))
}

/** `Thu 24 December`, with the year when it is not `year`. */
export function dateWord(date: string, year: number): string {
  const m = DATE.exec(date)
  if (!m) return ''
  const p = fields(Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3])))
  return `${WEEKDAYS[p.weekday]} ${p.day} ${MONTH_NAMES[p.month - 1]}${p.year === year ? '' : ` ${p.year}`}`
}

/** The sentence: words, and a gap for each thing that can be changed. */
export function sentenceOf(form: Form, timezone: string, year: number): SentencePart[] {
  const zone: SentencePart = { id: 'zone', text: zoneText(timezone), label: 'time zone' }
  switch (form.kind) {
    case 'every': {
      const words = (spanText(form.every) ?? '').replace(/^1 /, '')
      const gap: SentencePart = { id: 'every', text: words, label: 'how often' }
      // Hours are counted from midnight, so whose midnight matters.
      return form.every > HOUR ? ['Every', gap, ', from midnight in', zone] : ['Every', gap]
    }
    case 'days':
      return [
        'Every',
        { id: 'days', text: dayWord(form.days), label: 'days' },
        'at',
        { id: 'time', text: listText(form.times), label: 'time' },
        'in',
        zone,
      ]
    case 'once':
      return [
        'Once, on',
        { id: 'date', text: dateWord(form.date, year), label: 'date' },
        'at',
        { id: 'time', text: form.time, label: 'time' },
        'in',
        zone,
      ]
    case 'expression':
      return ['When', { id: 'expression', text: form.expression, label: 'cron expression' }, 'matches in', zone]
  }
}

/** The gap that opens first. */
export const firstSlot = (form: Form): Slot =>
  form.kind === 'every' ? 'every' : form.kind === 'days' ? 'days' : form.kind === 'once' ? 'date' : 'expression'

/** Another kind of schedule, keeping what the two have in common. */
export function turnInto(kind: Form['kind'], form: Form, clock: Clock, now: number): Form {
  if (form.kind === kind) return form
  const time = form.kind === 'days' ? form.times[0] : form.kind === 'once' ? form.time : '09:00'
  if (kind === 'every') return { kind, every: 15 * MINUTE }
  if (kind === 'days') return { kind, days: EVERY_DAY, times: [time] }
  if (kind === 'once') {
    // Today when that time is still to come, else tomorrow.
    const today = parts(clock, now)
    const later = time > `${two(today.hour)}:${two(today.minute)}`
    const p = fields(Date.UTC(today.year, today.month - 1, today.day + (later ? 0 : 1)))
    return { kind, date: `${p.year}-${two(p.month)}-${two(p.day)}`, time }
  }
  const written = expressionOf(form)
  return { kind, expression: 'expression' in written ? written.expression : '0 0 9 * * *' }
}

/** The form with every time `minutes` later; null when that crosses midnight or it has no time to move. */
export function moved(form: Form, minutes: number): Form | null {
  if (form.kind !== 'days' && form.kind !== 'once') return null
  const later = (time: string) => {
    const m = TIME.exec(time)
    const at = m ? Number(m[1]) * 60 + Number(m[2]) + minutes : -1
    return at >= 0 && at < 1440 ? `${two(Math.floor(at / 60))}:${two(at % 60)}` : null
  }
  if (form.kind === 'once') {
    const time = later(form.time)
    return time === null ? null : { ...form, time }
  }
  const times = form.times.map(later)
  return times.every((t): t is string => t !== null) ? { ...form, times } : null
}
