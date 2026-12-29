/** How fast an environment answered, of every hundred requests: iii cloud counts how many came back within 0.1, 0.3, 1.2 and 5 s, and nothing finer. */

import type { Bars, Deployment } from './api'
import { slice, sum } from './day'
import { HOUR } from './words'

export interface Speed {
  from: number
  to: number
  requests: number
  /** Of a hundred: how many in each band, the fastest first. */
  bands: readonly number[]
  /** Of a hundred: how many failed. */
  failed: number
}
/** What each band is, as the end of a sentence. */
export const BANDS = ['up to 0.1 s', '0.1 to 0.3 s', '0.3 to 1.2 s', '1.2 to 5 s', 'more than 5 s'] as const

export function speedOf(b: Bars, from: number, to: number): Speed | null {
  const cut = slice(b, from, to)
  if (!cut.within || !cut.timed) return null
  const timed = sum(cut.timed)
  if (!timed) return null
  // Each says how many came back within it: rounded there, so that a share is the same wherever it is said, and a band is what one has over the one before.
  const within = [...cut.within.map((one) => Math.round((100 * Math.min(timed, sum(one))) / timed)), 100]
  const [requests, errors] = [sum(cut.requests), sum(cut.errors)]
  return {
    from: cut.from,
    to: cut.from + cut.requests.length * cut.every,
    requests,
    bands: within.map((n, i) => Math.max(0, n - (within[i - 1] ?? 0))),
    failed: errors ? Math.max(1, Math.round((100 * errors) / Math.max(1, requests))) : 0,
  }
}
/** The band of the nth of a hundred, from the fastest. */
export function bandAt(s: Speed, n: number): number {
  let before = 0
  for (const [i, many] of s.bands.entries()) {
    before += many
    if (n <= before) return i
  }
  return s.bands.length - 1
}
export const quickOf = (s: Speed): number => s.bands[0] + s.bands[1]
/** The whole hour a moment is the end of; null, or a moment before the day: the newest one. */
export function hourOf(b: Bars, at: number | null): { from: number; to: number } {
  const end = b.from + b.requests.length * b.every
  const to =
    at === null || at < b.from ? end : Math.min(end, (Math.floor((at - b.from) / b.every) + 1) * b.every + b.from)
  return { from: to - HOUR, to }
}
/** The version before the one that served then, and its last hour, where the day still has it. */
export function lastHourBefore(
  all: readonly Deployment[],
  b: Bars,
  serving: Deployment | null,
): { number: number; from: number; to: number } | null {
  const live = serving?.finishedAt
  if (!live) return null
  const before = all
    .filter((d) => d.status === 'ready' && d.finishedAt !== null && d.finishedAt < live)
    .sort((x, y) => (y.finishedAt as number) - (x.finishedAt as number))[0]
  const to = b.from + Math.floor((live - b.from) / b.every) * b.every
  const from = to - HOUR
  return before && from >= b.from && (before.finishedAt as number) <= from ? { number: before.number, from, to } : null
}
