/**
 * One request, from its first line to its last. It is what the workers wrote
 * with its id: no step of it is measured, so a long silence is told as one,
 * with who spoke before and after it.
 */

import { took } from './logs'
import type { LogLine } from './logs-lines'
import { grouped, many } from './words'

export interface Step {
  /** Its place among them. */
  n: number
  line: LogLine
  /** Since the first line, and since the one before. */
  after: number
  gap: number
}
export interface Request {
  steps: readonly Step[]
  /** Who took part, in the order they first spoke. */
  who: readonly string[]
  total: number
  errors: number
  /** The silence that took most of it: the step that ended it. */
  longest: number | null
  /** What it was answered with, where a worker wrote so. */
  answered: { step: number; status: number } | null
}

/** So much of a request in one silence is worth saying. */
const MOST = 0.4
const ANSWER = /^(?:GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS) \S+ ([1-5]\d\d)\b/

export function requestOf(lines: readonly LogLine[]): Request | null {
  if (!lines.length) return null
  const all = [...lines].sort((a, b) => a.at - b.at)
  const steps = all.map((line, i) => ({ n: i, line, after: line.at - all[0].at, gap: i ? line.at - all[i - 1].at : 0 }))
  const total = steps[steps.length - 1].after
  const long = steps.reduce((best, s, i) => (s.gap > steps[best].gap ? i : best), 0)
  // The worker that began it says how it ended; of several, the last one.
  let answered: Request['answered'] = null
  steps.forEach((s, i) => {
    const status = ANSWER.exec(s.line.text)?.[1]
    if (status) answered = { step: i, status: Number(status) }
  })
  return {
    steps,
    who: [...new Set(all.map((l) => l.who))],
    total,
    errors: all.filter((l) => l.level === 'error').length,
    longest: total >= 20 && steps[long].gap >= total * MOST ? long : null,
    answered,
  }
}

/** `742 ms, 634 of them in shipping`. */
export function requestTitle(r: Request): string {
  if (r.steps.length === 1) return 'One line is all it wrote'
  const whole = took(r.total)
  if (r.longest === null)
    return r.who.length === 1 ? `${whole} in ${r.who[0]}` : `${whole} through ${r.who.length} workers`
  const [before, step] = [r.steps[r.longest - 1], r.steps[r.longest]]
  const long = took(step.gap)
  const [unit, of] = [whole.split(' ')[1], long.split(' ')]
  const where =
    before.line.who === step.line.who ? `in ${step.line.who}` : `between ${before.line.who} and ${step.line.who}`
  return `${whole}, ${of[1] === unit ? of[0] : long} of them ${where}`
}
/** What an agent is told of it: its times and its id, none of its words. */
export const requestSays = (r: Request, trace: string): string =>
  `A request took ${requestTitle(r)}. It wrote ${many(r.steps.length, 'line')}${
    r.errors ? `, ${many(r.errors, 'error')} among them` : ''
  }. Its id is ${trace.replace(/[^0-9a-z-]/gi, '').slice(0, 64)}`

/** From the first line a worker wrote to its last, by their places. */
export interface Span {
  who: string
  first: number
  last: number
}
export const spansOf = (r: Pick<Request, 'steps' | 'who'>): Span[] =>
  r.who.map((who) => {
    const mine = r.steps.filter((s) => s.line.who === who)
    return { who, first: mine[0].n, last: mine[mine.length - 1].n }
  })

/** A wait is as tall as it was long: twice as long, twice as tall. `whole`: all of its time, in dp. */
export const drawn = (gap: number, total: number, whole: number): number =>
  total > 0 ? Math.round((gap / total) * whole) : 0
/** `+61`, in ms until ten seconds; `−1,200` before it began. */
export const since = (ms: number): string => {
  const n = Math.abs(ms)
  return n === 0 ? '0' : `${ms < 0 ? '−' : '+'}${n < 10_000 ? grouped(n) : took(n)}`
}
