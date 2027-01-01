// After T3 Code's `wrappedReport.ts`: see NOTICE.
import { daysOf, HOUR_MS, type Turn, type Typed } from './days.ts'
import type { Report, Span } from './types.ts'

/** A break is long enough to have left the computer and short enough to be one absence. */
const BREAK_HOURS = { least: 3, most: 16 }

/** A run open for longer than this may be waiting for an answer, so it does not count as work. */
export const LONGEST_WORKING_RUN_HOURS = 3

/** The moment most spans were open. One that ends as another starts does not overlap it. */
export function busiestMoment(spans: readonly Span[]): Report['peak'] {
  const events = spans
    .flatMap((span) => [
      { at: span.startedAt, change: 1 },
      { at: span.endedAt, change: -1 },
    ])
    .sort((a, b) => a.at - b.at || a.change - b.change)
  let open = 0
  let most = 0
  let peakAt = 0
  for (const { at, change } of events) {
    open += change
    if (open > most) {
      most = open
      peakAt = at
    }
  }
  if (most === 0) return undefined
  return {
    at: peakAt,
    spans: spans
      .filter((span) => span.startedAt <= peakAt && span.endedAt > peakAt)
      .map(({ startedAt, endedAt }) => ({ startedAt, endedAt }))
      .sort((a, b) => a.startedAt - b.startedAt),
  }
}

export const workingRuns = (turns: readonly Turn[]) =>
  turns.filter(
    ({ startedAt, endedAt, isTooLong }) => !isTooLong && endedAt - startedAt <= LONGEST_WORKING_RUN_HOURS * HOUR_MS,
  )

export function busiestBreak(prompts: readonly Typed[], turns: readonly Turn[]): Report['away'] {
  let best: Report['away']
  for (let index = 1; index < prompts.length; index += 1) {
    const startedAt = prompts[index - 1]!.sentAt
    const endedAt = prompts[index]!.sentAt
    const length = (endedAt - startedAt) / HOUR_MS
    if (length < BREAK_HOURS.least || length > BREAK_HOURS.most) continue
    const during = turns.filter((turn) => turn.endedAt > startedAt && turn.startedAt < endedAt)
    const spans = workingRuns(during)
      .map((run) => ({
        startedAt: Math.max(run.startedAt, startedAt),
        endedAt: Math.min(run.endedAt, endedAt),
        threadId: run.threadId,
      }))
      .sort((a, b) => a.startedAt - b.startedAt)
    const agentHours = spans.reduce((total, span) => total + span.endedAt - span.startedAt, 0) / HOUR_MS
    // Less work than time away is nothing to tell.
    if (agentHours > length && agentHours > (best?.agentHours ?? 0)) {
      best = { startedAt, endedAt, agentHours, spans }
    }
  }
  return best
}

export function busiestWorkday(runs: readonly Turn[], dayOf: (at: number) => string): Report['workday'] {
  const first = runs.reduce((least, { startedAt }) => Math.min(least, startedAt), Infinity)
  const last = runs.reduce((most, { endedAt }) => Math.max(most, endedAt), 0)
  const days = daysOf(first, last, dayOf).map((day) => ({
    ...day,
    agentHours: 0,
    threads: new Map<string, number>(),
  }))
  for (const { threadId, startedAt, endedAt } of runs) {
    let from = startedAt
    for (const entry of days) {
      if (from >= endedAt) break
      if (from >= entry.endsAt) continue
      const to = Math.min(endedAt, entry.endsAt)
      const hours = (to - from) / HOUR_MS
      entry.agentHours += hours
      entry.threads.set(threadId, (entry.threads.get(threadId) ?? 0) + hours)
      from = to
    }
  }
  const best = days.reduce<(typeof days)[number] | undefined>(
    (top, entry) => (entry.agentHours > (top?.agentHours ?? 0) ? entry : top),
    undefined,
  )
  if (!best || Math.round(best.agentHours) <= 24) return undefined
  return {
    day: best.day,
    agentHours: best.agentHours,
    threads: Array.from(best.threads, ([threadId, hours]) => ({ threadId, hours })).sort((a, b) => b.hours - a.hours),
  }
}
