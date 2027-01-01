// After T3 Code's `wrappedReport.ts`: see NOTICE.
import { PERIOD_LIMITS, type Period, type Typed } from './days.ts'
import type { HistoryModel, Report, Trend, Unit } from './types.ts'

export interface Task {
  readonly from: HistoryModel | undefined
  readonly to: HistoryModel | undefined
}

/** Average prompts on an active day, per period. */
export function trend(periods: readonly Period[], unit: Unit): Trend | undefined {
  const round = Math.round
  const bars = periods.map((period) => {
    const value = period.enough ? period.prompts.length / period.days.size : null
    return {
      start: period.start,
      value,
      named: value !== null && period.days.size >= PERIOD_LIMITS[unit].activeDays,
    }
  })
  const candidates = bars.filter((bar) => bar.named)
  if (candidates.length < 3) return undefined
  const peak = candidates.reduce((top, bar) => (bar.value! > top.value! ? bar : top))
  // A period that just started can have a wild average. It may not stand taller than the peak.
  const shown = bars.map((bar) => (bar.value !== null && bar.value > peak.value! ? { ...bar, value: null } : bar))
  const drawn = shown.slice(
    shown.findIndex((bar) => bar.value !== null),
    shown.findLastIndex((bar) => bar.value !== null) + 1,
  )
  const oldest = drawn.findIndex((bar) => bar.named)
  const latest = drawn.findLastIndex((bar) => bar.named)
  const from = drawn[oldest]!.value!
  const to = drawn[latest]!.value!
  if (from === 0) return undefined
  // One day against another is mostly noise.
  const changed = unit !== 'day' && round(from) !== round(to) && (to / from >= 1.5 || to / from <= 0.67)
  // Without a change, the card names the peak. Two equal bars have none.
  const tied = drawn.filter((bar) => bar.value !== null && round(bar.value) === round(peak.value!))
  if (!changed && tied.length > 1) return undefined
  return {
    bars: drawn.map(({ start, value }) => ({ start, value })),
    peak: drawn.findIndex((bar) => bar.start === peak.start),
    latest,
    changedFrom: changed ? oldest : null,
  }
}

export function familyShares(periods: readonly Period[], unit: Unit): Report['families'] {
  if (periods.filter((period) => period.enough).length < (unit === 'month' ? 2 : 3)) return undefined
  return periods.map(({ start, prompts, enough }) => ({
    start,
    shares: enough
      ? Object.fromEntries(
          Array.from(
            Map.groupBy(prompts, (prompt) => prompt.family),
            ([family, list]) => [family, list.length / prompts.length],
          ),
        )
      : null,
  }))
}

export function mainModel(prompts: readonly Typed[]): Report['mainModel'] {
  const tops = Array.from(
    Map.groupBy(prompts, (prompt) => prompt.day),
    ([day, list]) => {
      // Models without a public name count as one, so that none of the others takes their days.
      const [top] = Array.from(Map.groupBy(list, (prompt) => prompt.model?.name).values()).sort(
        (a, b) => b.length - a.length,
      )
      return { day, model: top![0]!.model }
    },
  )
  const [most] = Array.from(Map.groupBy(tops, ({ model }) => model?.name).values()).sort((a, b) => b.length - a.length)
  if (!most?.[0]?.model) return undefined
  const days = tops.flatMap(({ day, model }) => (model ? [{ day, model }] : []))
  const ranking = Array.from(Map.groupBy(days, (entry) => entry.model.name).values(), (list) => ({
    model: list[0]!.model,
    days: list.length,
  })).sort((a, b) => b.days - a.days)
  if (days.length < 5 || ranking.length < 2) return undefined
  return { days: days.map(({ day, model }) => ({ day, model: model.name })), ranking }
}

export function handoffs(tasks: readonly Task[]): Report['handoffs'] {
  // A model that starts copies of itself would hide who works with whom.
  const between = tasks.flatMap(({ from, to }) => (from && to && from.name !== to.name ? [{ from, to }] : []))
  if (between.length < 50) return undefined
  return Array.from(Map.groupBy(between, ({ from, to }) => `${from.name}\n${to.name}`).values(), (list) => ({
    from: list[0]!.from,
    to: list[0]!.to,
    tasks: list.length,
  }))
    .sort((a, b) => b.tasks - a.tasks)
    .filter((pair) => pair.tasks >= between.length * 0.02)
    .slice(0, 10)
}

export function hoursOfDay(prompts: readonly Typed[]): Report['hours'] {
  const hours = Array.from({ length: 24 }, () => 0)
  for (const prompt of prompts) hours[prompt.hour]! += 1
  const at = (hour: number) => hours[hour % 24]!
  // A quiet hour has under a quarter of an average hour's prompts.
  const quietBelow = prompts.length / 24 / 4
  let quiet = { from: 0, length: 0 }
  for (let from = 0; from < 24; from += 1) {
    let length = 0
    while (length < 24 && at(from + length) < quietBelow) length += 1
    if (length > quiet.length) quiet = { from, length }
  }
  if (prompts.length < 100) return undefined
  return {
    prompts: hours,
    busiest: hours.indexOf(Math.max(...hours)),
    ...(quiet.length < 3 ? {} : { quiet }),
  }
}
