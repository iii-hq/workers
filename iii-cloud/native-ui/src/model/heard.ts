/** What a chart is and what it shows, in one sentence: the name a screen reader says for it. */

import type { Bars } from './api'
import { sum } from './day'
import { and, bytes, grouped, lasting, MINUTE, many } from './words'

const some = (parts: readonly (string | false | null)[]): string[] => parts.filter((x): x is string => !!x)

/** `courier production, the last three hours: 5,812 requests, 60 failed`. */
export function requestsHeard(what: string, b: Bars): string {
  if (b.asOf === null) return `${what}: its requests aren’t counted`
  const failed = sum(b.errors)
  return `${what}: ${some([many(sum(b.requests), 'request'), failed > 0 && `${grouped(failed)} failed`]).join(', ')}`
}
/** The ones that failed are drawn over the others, and are a chart of their own to who hears them. */
export const failedHeard = (what: string, b: Bars): string => {
  const n = sum(b.errors)
  return `The ${n === 1 ? 'one' : grouped(n)} that failed. ${what}`
}

/** `Memory of tracker, of 1 GiB: at most 99% of it, restarted 6 times`. */
export function memoryHeard(
  title: string,
  points: readonly (number | null)[],
  limit: number | null,
  restarts: number,
): string {
  const read = points.filter((p): p is number => p !== null)
  if (!read.length) return `${title}: not read`
  const top = Math.max(...read)
  return `${title}: ${some([
    limit ? `at most ${Math.round((100 * top) / limit)}% of it` : `at most ${bytes(top)}`,
    restarts > 0 && `restarted ${many(restarts, 'time')}`,
  ]).join(', ')}`
}

/** `How long the last 12 versions took to go live: 6 minutes at most, usually 4 minutes, 2 failed`. */
export function tookHeard(took: readonly (number | null)[], usual: number | null, failed: number): string {
  const read = took.filter((ms): ms is number => !!ms)
  const what = `How long ${took.length === 1 ? 'the version' : `the ${took.length} versions`} here took to go live`
  return `${what}: ${some([
    read.length ? `${lasting(Math.max(...read))} at most` : 'not known',
    usual !== null && `usually ${lasting(usual)}`,
    failed > 0 && `${grouped(failed)} failed`,
  ]).join(', ')}`
}
/** `How long each version served: #56 the longest, 20 hours`. */
export function servedHeard(served: readonly { number: number; ms: number | null }[]): string {
  const read = served.filter((s) => s.ms)
  if (!read.length) return 'How long each version served: not known'
  const top = read.reduce((a, s) => ((s.ms as number) > (a.ms as number) ? s : a))
  return `How long each version served: #${top.number} the longest, ${lasting(top.ms as number)}`
}
/** `Given at` a time, for who hears it: how long ago it was, and never its whole date. */
export function whenHeard(words: string, ms: number): string {
  const what = words.replace(/,? ?(at|on|from|after)$|,$/, '')
  if (/until$/.test(what)) return ms < 0 ? `${what.replace(/until$/, 'for')} ${lasting(-ms)}` : what
  // One that is to come. A clock a little behind iii cloud's makes nothing of now a time to come.
  if (ms < -MINUTE) return `${what}, in ${lasting(-ms)}`
  return `${what}${/since$/.test(what) || !what ? ' ' : ', '}${lasting(ms)} ago`.trim()
}
/** `Shares answered within 0.3 seconds: from 40% to 92%`. */
export function quickHeard(shares: readonly (number | null)[]): string {
  const read = shares.filter((s): s is number => s !== null)
  const what = 'The share of requests answered within 0.3 seconds'
  if (!read.length) return `${what}: not known`
  const [low, high] = [Math.min(...read), Math.max(...read)].map(Math.round)
  return `${what}: ${low === high ? `${low}%` : `from ${low}% to ${high}%`}`
}
/** `Warnings and errors in the log: 12 warnings, 549 errors`. */
export const problemsHeard = (read: { warn: readonly number[]; error: readonly number[] } | null): string => {
  if (!read) return 'Warnings and errors in the log: not read'
  const { warn, error } = read
  return `Warnings and errors in the log: ${
    and(some([sum(warn) > 0 && many(sum(warn), 'warning'), sum(error) > 0 && many(sum(error), 'error')])) || 'none'
  }`
}
