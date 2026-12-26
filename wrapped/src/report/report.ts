// After T3 Code's `wrappedReport.ts`: see NOTICE.
import { busiestBreak, busiestMoment, busiestWorkday, workingRuns } from './agents.ts'
import { addDays, daysBetween, splitPeriods, type Turn, type Typed } from './days.ts'
import { familyShares, handoffs, hoursOfDay, type ModelPrompt, mainModel, trend } from './prompts.ts'
import { spendReport } from './spend.ts'
import { titleOf } from './title.ts'
import { type History, MIN_PROMPTS, type Report, type Unit } from './types.ts'

/** With fewer prompts than this, the longest chat is an ordinary one. */
const LONG_THREAD_PROMPTS = 40
const QUARTER_HOUR_MS = 900_000

/** The day and hour on the person's clock. */
function localClock(timeZone: string, firstDay: string) {
  const parts = new Intl.DateTimeFormat('en-CA', {
    timeZone,
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    hourCycle: 'h23',
  })
  // Every time zone is a multiple of 15 minutes off, so what lies in the same
  // quarter of an hour shares its day and hour.
  const known = new Map<number, { readonly day: string; readonly hour: number }>()
  return (at: number) => {
    const bucket = Math.floor(at / QUARTER_HOUR_MS)
    const hit = known.get(bucket)
    if (hit !== undefined) return hit
    const part = Object.fromEntries(parts.formatToParts(at).map(({ type, value }) => [type, value]))
    const hour = Number(part.hour)
    // Late nights belong to the evening before, so a day starts at 6 AM. None is before January 1.
    const day = addDays(`${part.year}-${part.month}-${part.day}`, hour < 6 ? -1 : 0)
    const entry = { day: day < firstDay ? firstDay : day, hour }
    known.set(bucket, entry)
    return entry
  }
}

export function buildReport(history: History, year: number, timeZone: string): Report {
  const localOf = localClock(timeZone, `${year}-01-01`)
  const dayOf = (at: number) => localOf(at).day
  const thread = (index: number) => history.threads[index] ?? ''
  const model = (index: number | undefined) => (index === undefined ? undefined : history.models[index])

  // One paste can arrive as many messages, so count messages in quick succession once.
  const lastSent = new Map<number, number>()
  const prompts = history.prompts.flatMap(({ t, at, family, m }): Typed[] => {
    const gap = at - (lastSent.get(t) ?? 0)
    lastSent.set(t, at)
    return gap < 2_000 ? [] : [{ threadId: thread(t), sentAt: at, family, model: model(m), ...localOf(at) }]
  })
  const turns = history.turns.map(([t, startedAt, endedAt]): Turn => ({ threadId: thread(t), startedAt, endedAt }))
  const ownThreads = new Set(prompts.map(({ threadId }) => threadId))
  const first = prompts[0]
  const last = prompts.at(-1)
  const activeDays = first && last ? daysBetween(first.day, last.day) + 1 : 0
  const unit: Unit = activeDays > 84 ? 'month' : activeDays > 14 ? 'week' : 'day'
  const peak = busiestMoment(turns)
  const peakAgents = peak?.spans.length ?? 0
  const base: Report = {
    year,
    unit,
    since: first?.day ?? null,
    prompts: prompts.length,
    settledThreads: history.settled.filter((t) => ownThreads.has(thread(t))).length,
    daily: Array.from(
      Map.groupBy(prompts, ({ day }) => day),
      ([day, list]) => ({ day, prompts: list.length }),
    ),
    peakAgents,
    title: 'regular',
    titleValue: prompts.length,
  }
  if (!first || prompts.length < MIN_PROMPTS) return base

  const periods = splitPeriods(prompts, unit)
  const [longest] = Array.from(Map.groupBy(prompts, ({ threadId }) => threadId)).sort(
    (a, b) => b[1].length - a[1].length,
  )
  const runs = workingRuns(turns)
  const tasks = history.tasks.map(({ from, to }) => ({ from: model(from), to: model(to) }))
  const parts: Partial<Report> = {
    peak,
    longestThread:
      longest && longest[1].length >= LONG_THREAD_PROMPTS
        ? {
            threadId: longest[0],
            prompts: longest[1].length,
            days: Array.from(
              Map.groupBy(longest[1], ({ day }) => day),
              ([day, sent]) => ({ day, prompts: sent.length }),
            ),
          }
        : undefined,
    away: busiestBreak(prompts, turns),
    workday: runs.length > 0 ? busiestWorkday(runs, dayOf) : undefined,
    spend: spendReport(history, prompts, dayOf),
    families: familyShares(periods, unit),
    mainModel: mainModel(
      prompts.flatMap((prompt): ModelPrompt[] =>
        prompt.model === undefined ? [] : [{ ...prompt, model: prompt.model }],
      ),
    ),
    handoffs: handoffs(tasks),
    promptsPerDay: trend(periods, unit),
    hours: hoursOfDay(prompts),
  }
  return {
    ...base,
    ...titleOf(prompts, runs, tasks.length, peakAgents),
    ...(Object.fromEntries(Object.entries(parts).filter(([, part]) => part !== undefined)) as Partial<Report>),
  }
}
