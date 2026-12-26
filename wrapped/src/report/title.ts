// After T3 Code's `wrappedReport.ts`: see NOTICE.
import { type Turn, type Typed, weekday } from './days.ts'
import type { Report, Title } from './types.ts'

/** How much of each is a lot for anybody. The README lists them too. */
export const LIMITS = {
  /** Agents working at the same moment. */
  airTrafficController: 10,
  /** Tasks agents handed to each other, for every prompt. */
  middleManager: 0.5,
  /** Minutes agents worked, for every prompt. */
  absenteeBoss: 45,
  /** Prompts on the busiest day. */
  speedrunner: 120,
  /** Share of the prompts from midnight to 5 AM. */
  nightShift: 0.2,
  /** Share of the prompts from 5 to 9 AM. */
  openingShift: 0.3,
  /** Share of the prompts on a Saturday or Sunday. */
  weekendWarrior: 0.4,
} as const satisfies Partial<Record<Title, number>>

/** Fewer handed over tasks than this make nobody a manager. */
const MIN_TASKS = 50
/** Shares of a handful of prompts say nothing. */
const MIN_FOR_SHARES = 50
/** Labs whose models have to work for a free agent. */
const FREE_AGENT_FAMILIES = 3

/**
 * What stands out most, as a job title: the number furthest past its limit.
 * Nobody is compared with other people, as this worker knows of none.
 */
export function titleOf(
  prompts: readonly Typed[],
  runs: readonly Turn[],
  tasks: number,
  peakAgents: number,
): Pick<Report, 'title' | 'titleValue'> {
  const enough = prompts.length >= MIN_FOR_SHARES
  const share = (matches: (prompt: Typed) => boolean) => (enough ? prompts.filter(matches).length / prompts.length : 0)
  const agentMinutes = runs.reduce((total, { startedAt, endedAt }) => total + (endedAt - startedAt) / 60_000, 0)
  const values: Record<keyof typeof LIMITS, number> = {
    airTrafficController: peakAgents,
    middleManager: tasks,
    absenteeBoss: enough ? agentMinutes / prompts.length : 0,
    speedrunner: Math.max(...Array.from(Map.groupBy(prompts, ({ day }) => day).values(), ({ length }) => length)),
    nightShift: share(({ hour }) => hour < 5),
    openingShift: share(({ hour }) => hour >= 5 && hour < 9),
    weekendWarrior: share(({ day }) => weekday(day) >= 5),
  }
  const limits = { ...LIMITS, middleManager: Math.max(MIN_TASKS, prompts.length * LIMITS.middleManager) }
  const past = (title: keyof typeof LIMITS) => values[title] / limits[title]
  const title = (Object.keys(LIMITS) as (keyof typeof LIMITS)[]).reduce((top, next) =>
    past(next) > past(top) ? next : top,
  )
  if (past(title) >= 1) return { title, titleValue: values[title] }
  const families = new Set(prompts.map(({ family }) => family).filter((family) => family !== 'other')).size
  return families >= FREE_AGENT_FAMILIES
    ? { title: 'freeAgent', titleValue: families }
    : { title: 'regular', titleValue: prompts.length }
}
