/** How fast a queue moves, from the worker's last minutes, and what follows from it. */

import type { Hue } from '@iii-dev/native-ui'
import type { Letter, Queue, Recent } from './api'
import {
  type Clock,
  clockTime,
  count,
  grouped,
  listText,
  MINUTE,
  onText,
  plural,
  SECOND,
  spanText,
  whenText,
} from './time'

const sum = (all: readonly number[]): number => all.reduce((a, b) => a + b, 0)

/** Half a minute of counts at least: less says nothing about a minute. */
const ENOUGH = 3

export interface Pace {
  /** A minute. */
  arrive: number
  leave: number
  /** Over so long. */
  span: number
  arrived: number
  done: number
  gaveUp: number
}

export function paceOf(q: Queue): Pace | null {
  const r = q.recent
  if (!r || r.done.length < ENOUGH) return null
  const span = r.done.length * r.every
  const [arrived, done, gaveUp] = [sum(r.arrived), sum(r.done), sum(r.gaveUp)]
  // One that gives up leaves the line too.
  return { span, arrived, done, gaveUp, arrive: (arrived * MINUTE) / span, leave: ((done + gaveUp) * MINUTE) / span }
}

/** What fits a chart, up and down: a burst well past what is usual is cut there, so it doesn't flatten the others. */
export interface Scale {
  up: number
  down: number
}

/** Nine in ten of the stretches have this many or fewer. */
const usualOf = (counts: readonly number[]): number =>
  [...counts].sort((a, b) => a - b)[Math.max(0, Math.ceil(counts.length * 0.9) - 1)] ?? 0

/** One scale for these queues. */
export function scaleOf(queues: readonly Queue[]): Scale {
  const kept = queues.flatMap((q) => (q.recent ? [q.recent] : []))
  const usual = Math.max(0, ...kept.flatMap((r) => [usualOf(r.arrived), usualOf(r.done)]))
  const top = (sides: readonly (readonly number[])[]) => {
    const most = Math.max(0, ...sides.map((counts) => Math.max(0, ...counts)))
    return usual > 0 && most > 3 * usual ? Math.min(most, Math.ceil(usual * 1.5)) : most
  }
  return { up: top(kept.map((r) => r.arrived)), down: top(kept.map((r) => r.done)) }
}

/** Where one queue's bars end on a scale. */
export const endsOf = (q: Queue, scale: Scale): Scale => ({
  up: Math.max(1, scale.up),
  down: Math.min(scale.down, Math.max(0, ...(q.recent?.done ?? []))),
})

/** The biggest burst a scale cuts, in words: `32 arrived at 02:46:20`. */
export function cutText(queues: readonly Queue[], scale: Scale, clock: Clock): string | null {
  let most: { n: number; text: string } | null = null
  for (const q of queues) {
    const r = q.recent
    if (!r) continue
    const ends = endsOf(q, scale)
    for (const [counts, end, did] of [
      [r.arrived, ends.up, 'arrived'],
      [r.done, ends.down, 'were done'],
    ] as const) {
      counts.forEach((n, i) => {
        if (n <= end || n <= (most?.n ?? 0)) return
        const at = clockTime(clock, r.until - (counts.length - i) * r.every, true)
        most = { n, text: `${grouped(n)} ${did}${queues.length > 1 ? ` in ${q.name}` : ''} at ${at}` }
      })
    }
  }
  return (most as { text: string } | null)?.text ?? null
}

/** Since when the last minutes are counted. */
export const countedFrom = (q: Queue): number => (q.recent ? q.recent.until - q.recent.done.length * q.recent.every : 0)

/** A rate under one a minute is said as a count: `3 in the last 5 min`. */
export function rateText(n: number, span: number): string {
  const rate = (n * MINUTE) / span
  if (n === 0) return `none in the last ${spanText(span)}`
  return rate < 1 ? `${n} in the last ${spanText(span)}` : `${grouped(rate)} a minute`
}

/** Of one that settled none in the last minutes: whether some were there already so long ago, or before all that is counted. */
function stood(r: Recent, ago = r.arrived.length * r.every): boolean {
  const since = r.arrived.length - Math.ceil(ago / r.every)
  return since >= 0 && (r.thereBefore ?? 1) + sum(r.arrived.slice(0, since)) > 0
}

/** So long one step of a worker's own work may take, and hold the ones behind it: the queue worker goes by the same. */
const LONG = 30 * MINUTE

/** The function they wait for is missing for less than a minute: its worker may only be starting again. */
const justGone = (q: Queue, now: number): boolean => q.nobodyRunsSince !== null && now - q.nobodyRunsSince < MINUTE

/** What one that another worker keeps does while some wait and none was settled in the last minutes. */
function stepOf(q: Queue, now: number): Move {
  if (q.running === null) return 'untimed'
  // All came in meanwhile: its worker may be starting again.
  if (q.recent && !stood(q.recent)) return 'moving'
  if (q.running) return q.runningSince !== null && now - q.runningSince > LONG ? 'stopped' : 'moving'
  return justGone(q, now) ? 'moving' : 'stopped'
}

/** Some of a person's run since before the last minute, and none was done in all of the time counted. */
export function isHeld(q: Queue): boolean {
  const [r, pace] = [q.recent, paceOf(q)]
  if (q.keeper || !r || !pace || pace.leave > 0 || !q.running) return false
  // One that came in the last minute is only on its way.
  return stood(r, MINUTE)
}

/** What keeps some of them in line: `nobody runs mailer::send now`; null when nothing is known to. */
export const missedText = (q: Queue): string | null =>
  q.waiting && q.nobodyRuns.length ? `nobody runs ${namesText(q.nobodyRuns)} now` : null

/** What one does while some wait and none was settled in the last minutes. */
function stillOf(q: Queue, now: number): Move {
  if (q.keeper) return stepOf(q, now)
  return justGone(q, now) || (q.recent && !stood(q.recent, MINUTE)) ? 'moving' : 'stopped'
}

/** How long until one sent now is handled: null when the pace doesn't tell. */
export function waitOf(q: Queue): number | null {
  if (q.waiting === null || q.unheard || missedText(q)) return null
  if (q.waiting === 0) return isHeld(q) ? null : 0
  const pace = paceOf(q)
  return pace && pace.leave > 0 ? (q.waiting / pace.leave) * MINUTE : null
}

/** When the line is gone at this pace; null when it does not get shorter. */
export function clearAt(q: Queue, now: number): number | null {
  const pace = paceOf(q)
  if (!q.waiting || !pace || missedText(q)) return null
  const net = pace.leave - pace.arrive
  return net > 0 && net >= pace.leave * 0.02 ? now + (q.waiting / net) * MINUTE : null
}

/**
 * `unknown`: the transport doesn't say what waits. `untimed`: it does, but not how fast it goes, or whether one runs
 * that holds the others. `counting`: the worker's first half minute. `unheard`: nobody listens. `held`: some run and
 * none is done.
 */
export type Move =
  | 'unknown'
  | 'untimed'
  | 'counting'
  | 'unheard'
  | 'quiet'
  | 'held'
  | 'moving'
  | 'shorter'
  | 'longer'
  | 'level'
  | 'stopped'

/** What the line does: a short one that keeps up is only `moving`. */
export function moveOf(q: Queue, now: number): Move {
  if (q.unheard) return 'unheard'
  if (q.waiting === null) return 'unknown'
  const pace = paceOf(q)
  if (!pace) return q.delivered === null ? 'untimed' : 'counting'
  if (!q.waiting) {
    if (isHeld(q)) return 'held'
    return pace.done + pace.arrived + (q.running ?? 0) === 0 ? 'quiet' : 'moving'
  }
  // The ones that went through say nothing of the ones that wait for a function nobody runs.
  if (missedText(q)) return pace.leave === 0 && stillOf(q, now) === 'stopped' ? 'stopped' : 'untimed'
  if (pace.leave === 0) return stillOf(q, now)
  if ((waitOf(q) ?? 0) < 30 * SECOND) return 'moving'
  if (clearAt(q, now) !== null) return 'shorter'
  return pace.arrive > pace.leave * 1.02 ? 'longer' : 'level'
}

/** Some wait and nothing moves: the gravest a queue can be. */
export const stands = (q: Queue, now: number): boolean => moveOf(q, now) === 'stopped'

/** Whether its line is one to know about: it takes a while, grows or stands. */
export const waits = (q: Queue, now: number): boolean => {
  if (missedText(q)) return true
  const move = moveOf(q, now)
  if (move === 'counting' || move === 'untimed' || move === 'unheard') return (q.waiting ?? 0) > 0
  return move !== 'unknown' && move !== 'quiet' && move !== 'moving'
}

/** `312 wait, 27 fewer each minute`. */
export function lineText(q: Queue, now: number): string {
  if (q.waiting === null) return 'This transport doesn’t say how many wait'
  const wait = q.waiting ? `${grouped(q.waiting)} ${plural(q.waiting, 'waits', 'wait')}` : 'No wait'
  const pace = paceOf(q)
  const run = q.running ? `${grouped(q.running)} ${plural(q.running, 'runs', 'run')}` : null
  const none = `none done in the last ${spanText(pace?.span ?? 0)}`
  const missed = missedText(q)
  if (missed && !q.unheard) return `${wait}, and ${missed}`
  // From the two rates as they are written, so the sum on the screen is right.
  const net = pace ? Math.round(pace.leave) - Math.round(pace.arrive) : 0
  switch (moveOf(q, now)) {
    case 'shorter':
      return net >= 1 ? `${wait}, ${grouped(net)} fewer each minute` : `${wait}, slowly fewer`
    case 'longer':
      return net <= -1 ? `${wait}, ${grouped(-net)} more each minute` : `${wait}, slowly more`
    case 'level':
      return `${wait}, as many come as go`
    case 'stopped':
      return [wait, run, none].filter(Boolean).join(', ')
    case 'held':
      return `${run}, ${none}`
    case 'unheard':
      return q.waiting ? `${wait}, and nobody listens` : 'Nobody listens now'
    case 'untimed':
      return pace ? `${wait}, ${none}` : wait
    default:
      // One step of another worker's that takes long: why nothing else moves.
      return q.keeper && run && pace?.leave === 0 ? `${wait}, ${run}` : wait
  }
}

/** Of a topic nobody listens to: what a message put back there does. */
export const unheardText = (q: Queue): string =>
  `Nobody listens to ${q.name} now: what goes back waits until a worker does.`

/** `Clear at 14:38`: when the line is gone, or null. */
export function clearText(q: Queue, clock: Clock, now: number): string | null {
  const at = clearAt(q, now)
  return at === null
    ? null
    : at - now > 24 * 60 * MINUTE
      ? 'clear in over a day'
      : `clear at ${whenText(clock, at, now)}`
}

/** How a queue that needs nobody is said in a line: `No wait · 22 a minute`. */
export function moveText(q: Queue, now: number): string {
  const pace = paceOf(q)
  const said = moveOf(q, now)
  // These say already that none was done.
  const rate = pace && !['held', 'stopped', 'untimed'].includes(said) ? rateText(pace.done, pace.span) : null
  return [lineText(q, now), rate].filter(Boolean).join(' · ')
}

/** Where `more` messages put back now would stand, and when the last of them leaves. */
export function putBackAt(q: Queue, more: number, now: number): number | null {
  const pace = paceOf(q)
  return pace && pace.leave > 0 && q.waiting !== null && !missedText(q)
    ? now + ((q.waiting + more) / pace.leave) * MINUTE
    : null
}

// ── Since the last visit ────────────────────────────────────────────────────

/** The totals of every queue at a moment. */
export interface Totals {
  at: number
  queues: Record<string, readonly [delivered: number, failed: number]>
}

export function totalsOf(queues: readonly Queue[], at: number): Totals {
  const all: Totals = { at, queues: {} }
  for (const q of queues) if (q.delivered !== null && q.failed !== null) all.queues[q.name] = [q.delivered, q.failed]
  return all
}

/** Totals as they were stored, or null. */
export function readTotals(raw: unknown): Totals | null {
  const t = raw as Totals | null
  if (!t || typeof t !== 'object' || typeof t.at !== 'number' || !t.queues || typeof t.queues !== 'object') return null
  const queues = Object.entries(t.queues).filter(
    ([, v]) => Array.isArray(v) && v.length === 2 && v.every(Number.isFinite),
  )
  return { at: t.at, queues: Object.fromEntries(queues) }
}

/** What was done since `base`; null when the store began again since, or the queue is new. */
export function sinceBase(q: Queue, base: Totals | null): { done: number; gaveUp: number } | null {
  const then = base?.queues[q.name]
  if (!then || q.delivered === null || q.failed === null) return null
  const [done, gaveUp] = [q.delivered - then[0], q.failed - then[1]]
  return done < 0 || gaveUp < 0 ? null : { done, gaveUp }
}

/**
 * Others went through and none gave up since: what failed works again.
 * Looked for since the last visit, then in the last minutes; the last
 * failure has to be from before.
 */
export function worksAgain(
  q: Queue,
  lastFailure: number | null,
  base: Totals | null,
): { since: number; done: number } | null {
  if (lastFailure === null || missedText(q)) return null
  const visit = base && lastFailure <= base.at ? sinceBase(q, base) : null
  if (base && visit && visit.done > 0 && visit.gaveUp === 0) return { since: base.at, done: visit.done }
  const pace = paceOf(q)
  const start = q.recent ? q.recent.until - (pace?.span ?? 0) : 0
  if (pace && pace.done > 0 && pace.gaveUp === 0 && lastFailure <= start) return { since: start, done: pace.done }
  return null
}

// ── What gave up, in words ──────────────────────────────────────────────────

/** `Sent at 11:30, 3 tries each.`, `Sent from 13:11 to 13:41, 5 tries each.` */
export function sentText(letters: readonly Letter[], clock: Clock, now: number): string {
  const sent = letters.flatMap((l) => (l.sentAt ? [l.sentAt] : []))
  const tries = letters.map((l) => l.attempts).filter((n) => n > 0)
  const most = Math.max(...tries)
  const each = !tries.length
    ? ''
    : letters.length === 1
      ? count(most, 'try', 'tries')
      : tries.every((n) => n === most)
        ? `${count(most, 'try', 'tries')} each`
        : `up to ${count(most, 'try', 'tries')} each`
  if (!sent.length) return each ? `${each[0].toUpperCase()}${each.slice(1)}.` : ''
  const [from, to] = [Math.min(...sent), Math.max(...sent)]
  const [first, last] = [whenText(clock, from, now), whenText(clock, to, now)]
  const when = first === last ? onText(clock, from, now) : `from ${first} to ${last}`
  return `Sent ${when}${each ? `, ${each}` : ''}.`
}

/** `thumbnails, search.index and more`. */
export const namesText = (names: readonly string[]): string =>
  names.length > 3 ? `${names.slice(0, 2).join(', ')} and ${names.length - 2} more` : listText(names)

const HUES: readonly Hue[] = ['blue', 'purple', 'amber', 'teal', 'green', 'rose']
/** A hue for each queue, by its place among all: the same on every screen. */
export function queueHues(names: readonly string[]): Map<string, Hue> {
  return new Map([...names].sort().map((name, i) => [name, HUES[i % HUES.length]]))
}
