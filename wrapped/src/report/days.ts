// After T3 Code's `wrappedReport.ts`: see NOTICE.
import type { Family, HistoryModel, Unit } from './types.ts'

/** Clocks change, and days start, on a whole minute in every time zone. Not always on a quarter of an hour. */
export const MINUTE_MS = 60_000
export const HOUR_MS = 60 * MINUTE_MS
export const DAY_MS = 24 * HOUR_MS

/** A message a person typed. */
export interface Typed {
  readonly threadId: string
  readonly sentAt: number
  readonly family: Family
  readonly model: HistoryModel | undefined
  readonly day: string
  readonly hour: number
}

export interface Turn {
  readonly threadId: string
  readonly startedAt: number
  readonly endedAt: number
  /** Open for too long to be all work, although what is left of it in the year is not. */
  readonly isTooLong?: boolean
}

export interface Period {
  readonly start: string
  readonly prompts: readonly Typed[]
  readonly days: ReadonlyMap<string, readonly Typed[]>
  readonly enough: boolean
}

/** Prompts a bar needs to be drawn, and active days it needs to be named in a sentence. */
export const PERIOD_LIMITS = {
  month: { prompts: 20, activeDays: 10 },
  week: { prompts: 8, activeDays: 3 },
  day: { prompts: 3, activeDays: 1 },
} as const satisfies Record<Unit, { prompts: number; activeDays: number }>

export const addDays = (day: string, days: number) =>
  new Date(Date.parse(day) + days * DAY_MS).toISOString().slice(0, 10)

export const daysBetween = (from: string, to: string) => Math.round((Date.parse(to) - Date.parse(from)) / DAY_MS)

/** 0 is Monday. */
export const weekday = (day: string) => (new Date(day).getUTCDay() + 6) % 7

export const periodStart = (day: string, unit: Unit) =>
  unit === 'month' ? `${day.slice(0, 7)}-01` : unit === 'week' ? addDays(day, -weekday(day)) : day

export const nextPeriod = (start: string, unit: Unit) =>
  unit === 'month' ? periodStart(addDays(start, 31), unit) : addDays(start, unit === 'week' ? 7 : 1)

/** Every period from the one with `first` to the one with `last`, empty ones too. */
export function periodStarts(first: string, last: string, unit: Unit): readonly string[] {
  const starts: string[] = []
  const end = periodStart(last, unit)
  for (let start = periodStart(first, unit); start <= end; start = nextPeriod(start, unit)) {
    starts.push(start)
  }
  return starts
}

export function splitPeriods(prompts: readonly Typed[], unit: Unit): readonly Period[] {
  const first = prompts[0]
  const last = prompts.at(-1)
  if (!first || !last) return []
  const byStart = Map.groupBy(prompts, (prompt) => periodStart(prompt.day, unit))
  const periods = periodStarts(first.day, last.day, unit).map((start): Period => {
    const list = byStart.get(start) ?? []
    return {
      start,
      prompts: list,
      days: Map.groupBy(list, (prompt) => prompt.day),
      enough: list.length >= PERIOD_LIMITS[unit].prompts,
    }
  })
  return periods.slice(
    periods.findIndex((period) => period.enough),
    periods.findLastIndex((period) => period.enough) + 1,
  )
}

/** Each day from `from` to `to` and when it ends. Asking for the day of every run would be slow. */
export function daysOf(from: number, to: number, dayOf: (at: number) => string) {
  const days: Array<{ readonly day: string; readonly endsAt: number }> = []
  for (let at = from; at < to; at = days.at(-1)!.endsAt) {
    const day = dayOf(at)
    let same = Math.floor(at / MINUTE_MS)
    let next = same + 26 * 60
    // January 1 has the night before it as well.
    while (dayOf(next * MINUTE_MS) === day) next += 26 * 60
    while (next - same > 1) {
      const middle = Math.floor((same + next) / 2)
      if (dayOf(middle * MINUTE_MS) === day) same = middle
      else next = middle
    }
    days.push({ day, endsAt: next * MINUTE_MS })
  }
  return days
}
