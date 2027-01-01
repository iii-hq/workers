// After T3 Code's `wrappedReport.ts`: see NOTICE.
import type { Typed } from './days.ts'
import type { Family, History, HistoryModel, Report } from './types.ts'

const MIN_SPEND_USD = 20

export function spendReport(
  history: History,
  prompts: readonly Typed[],
  dayOf: (at: number) => string,
): Report['spend'] {
  let totalUsd = 0
  let unlistedUsd = 0
  let since = Number.POSITIVE_INFINITY
  let until = 0
  const byModel = new Map<string, { model: HistoryModel; usd: number }>()
  const byFamily = new Map<Family, number>()
  const byDay = new Map<string, number>()
  for (const { at, family, usd, m } of history.spend) {
    totalUsd += usd
    since = Math.min(since, at)
    until = Math.max(until, at)
    const day = dayOf(at)
    byDay.set(day, (byDay.get(day) ?? 0) + usd)
    byFamily.set(family, (byFamily.get(family) ?? 0) + usd)
    const model = m === undefined ? undefined : history.models[m]
    if (!model) {
      unlistedUsd += usd
      continue
    }
    const known = byModel.get(model.name)
    if (known) known.usd += usd
    else byModel.set(model.name, { model, usd })
  }
  if (totalUsd < MIN_SPEND_USD) return undefined
  const sorted = Array.from(byModel.values()).sort((a, b) => b.usd - a.usd)

  // Prompts and money only compare where both are known.
  const [led] = Array.from(
    Map.groupBy(
      prompts.filter(({ sentAt }) => sentAt >= since && sentAt <= until),
      ({ family }) => family,
    ),
    ([family, list]) => ({ family, count: list.length }),
  ).sort((a, b) => b.count - a.count)
  const [paid] = Array.from(byFamily, ([family, usd]) => ({ family, usd })).sort((a, b) => b.usd - a.usd)
  const spendShare = paid ? paid.usd / totalUsd : 0
  const contrast =
    led && paid && led.family !== paid.family && led.family !== 'other' && paid.family !== 'other' && spendShare >= 0.55
      ? { promptFamily: led.family, spendFamily: paid.family, spendShare }
      : undefined
  const [peak] = Array.from(byDay, ([day, usd]) => ({ day, usd })).sort((a, b) => b.usd - a.usd)
  return {
    since: dayOf(since),
    until: dayOf(until),
    totalUsd,
    models: sorted.slice(0, 3),
    restUsd: sorted.slice(3).reduce((sum, { usd }) => sum + usd, unlistedUsd),
    ...(peak && peak.usd >= 1 ? { peakDay: peak } : {}),
    ...(contrast ? { contrast } : {}),
  }
}
