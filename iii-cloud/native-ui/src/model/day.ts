/** Requests over time: what a stretch of a day says, when something began, and what a moment held. */

import type { Bars, Env, Vitals } from './api'
import { grouped, HOUR, MINUTE, many } from './words'

/** A stretch where the requests failed. */
export interface Bad {
  from: number
  to: number
  errors: number
  requests: number
}

/** Most of them fail, however few they are: more than a stray one or two. */
const isMost = (requests: number, errors: number): boolean => errors >= 3 && errors * 2 > requests
/** Worth a red bar and a word: one in a hundred, and more than a stray one; or most of a few. */
export const isBad = (requests: number, errors: number): boolean =>
  (errors >= 5 && errors / Math.max(1, requests) >= 0.01) || isMost(requests, errors)
/** Failing, and not only a bad hour: one in twenty over the whole stretch. */
const isFailing = (b: Bad): boolean => b.errors / Math.max(1, b.requests) >= 0.05

/** A reading that fails for longer than this is no news any more. */
export const LOST = 5 * MINUTE
/** Its own reading of a day, as it is kept: `at` is when it last answered. */
interface Own {
  value: Bars | null
  at: number | null
  error: unknown
}
/** How much later the projects counted than it did; below 0: they counted nothing of it. */
export const laterIn = (own: Bars, all: Bars): number => (all.requests.length ? (all.asOf ?? 0) - (own.asOf ?? 0) : -1)
/**
 * Its day as it is best known, and whether that is still counted. Two answers tell it: its own, by the quarter of an
 * hour, and the projects', by the hour and asked for oftener. What was counted last is right. Its own has two minutes
 * to catch up with one count (there is one every five minutes), or a chart would change its steps at each of them; and
 * what fails for some minutes gives way to a count as old as its own too.
 */
export function dayOf(own: Own | undefined, all: Bars, now: () => number): readonly [bars: Bars, counted: boolean] {
  const mine = own?.value
  if (!own || !mine || mine.asOf === null) return [mine ?? all, true]
  const later = laterIn(mine, all)
  if (!own.error && later <= 0) return [mine, true]
  const age = now() - (own.at ?? 0)
  const lost = !!own.error && age > LOST
  if (later > 0 ? !!own.error || age > 2 * MINUTE || later > 6 * MINUTE : lost && later === 0) return [all, true]
  return [mine, !lost]
}

export const endOf = (b: Bars): number => b.from + b.requests.length * b.every

/** The whole stretches from `from` to `to`. */
export function slice(b: Bars, from: number, to: number): Bars {
  const first = Math.max(0, Math.floor((from - b.from) / b.every))
  const last = Math.max(first, Math.min(b.requests.length, Math.ceil((to - b.from) / b.every)))
  return {
    ...b,
    from: b.from + first * b.every,
    requests: b.requests.slice(first, last),
    errors: b.errors.slice(first, last),
    timed: b.timed?.slice(first, last) ?? null,
    quick: b.quick?.slice(first, last) ?? null,
    within: b.within?.map((one) => one.slice(first, last)),
  }
}

/** What is found of one never changes, for a day that was read never does: each answer asks it of all of them again. */
function ofEach<T>(find: (b: Bars, more: number) => T): (b: Bars, more?: number) => T {
  const found = new WeakMap<Bars, Map<number, T>>()
  return (b, more = 0) => {
    let mine = found.get(b)
    if (!mine) found.set(b, (mine = new Map()))
    if (!mine.has(more)) mine.set(more, find(b, more))
    return mine.get(more) as T
  }
}
const cut = ofEach((b, hours) => slice(b, endOf(b) - hours * HOUR, endOf(b)))
/** The last `hours`, up to the newest stretch: every environment's end together, so one clock crosses them all. */
export const lastHours = (b: Bars, hours: number): Bars => cut(b, hours)

export const sum = (of: readonly number[] | null): number => (of ?? []).reduce((a, n) => a + n, 0)

/** The stretch that holds a moment, or null outside of the day. */
export function indexAt(b: Bars, at: number): number | null {
  const i = Math.floor((at - b.from) / b.every)
  return i >= 0 && i < b.requests.length ? i : null
}
export const startOf = (b: Bars, i: number): number => b.from + i * b.every

/** How many stretches an hour is. */
const hourly = (b: Bars): number => Math.max(1, Math.round(HOUR / b.every))
/** Which stretches are bad: by themselves, or because most of an hour around them failed. Where few come only the hour says it. */
function marked(b: Bars): boolean[] {
  const bad = b.requests.map((n, i) => isBad(n, b.errors[i]))
  const wide = hourly(b)
  for (let i = 0; i + wide <= bad.length; i++) {
    const end = i + wide
    if (!isMost(sum(b.requests.slice(i, end)), sum(b.errors.slice(i, end)))) continue
    for (let j = i; j < end; j++) if (b.errors[j] * 2 > b.requests[j]) bad[j] = true
  }
  return bad
}

/** Every stretch of failing, oldest first; one without requests between two doesn't part them. */
export function badStretches(b: Bars): Bad[] {
  const out: Bad[] = []
  let open: Bad | null = null
  if (!b.errors.some((n) => n > 0)) return out
  const bad = marked(b)
  for (let i = 0; i < b.requests.length; i++) {
    const [requests, errors] = [b.requests[i], b.errors[i]]
    if (bad[i]) {
      if (!open) {
        open = { from: startOf(b, i), to: 0, errors: 0, requests: 0 }
        out.push(open)
      }
      open.to = startOf(b, i + 1)
      open.errors += errors
      open.requests += requests
    } else if (requests > 0) open = null
  }
  return out
}

/** The stretch of failing that still goes on: the newest one is still being counted, so the one before may be the last word. */
export const failingNow = ofEach((b): Bad | null => {
  const all = badStretches(b)
  const last = all[all.length - 1]
  if (!last || !isFailing(last)) return null
  for (let i = b.requests.length - 1; i >= 0 && startOf(b, i) >= last.to; i--) {
    // A few requests that worked in the newest stretch are not yet a recovery.
    if (b.requests[i] >= (i === b.requests.length - 1 ? 20 : 1)) return null
  }
  const hour = -hourly(b)
  const most = isMost(sum(b.requests.slice(hour)), sum(b.errors.slice(hour)))
  return most || endOf(b) - last.to <= Math.max(2 * b.every, 30 * MINUTE) ? last : null
})

/**
 * When it began: the first restart around the first failing stretch says it
 * to the second, else the stretch's own start. Without requests, the first of
 * the restarts that led here. null: nothing says when, or the restarts
 * aren't answered yet (`undefined`): a first guess would name another version.
 */
export function beganAt(b: Bars | null, vitals: Vitals | null | undefined): number | null {
  if (vitals === undefined) return null
  const bad = b && failingNow(b)
  const restarts = (vitals?.events ?? []).filter((e) => e.type !== 'scale').map((e) => e.at)
  if (b && bad) {
    const near = restarts.filter((at) => at >= bad.from - 5 * MINUTE && at < bad.from + b.every)
    return near.length ? Math.min(...near) : bad.from
  }
  if (!vitals?.workers.some((w) => w.looping)) return null
  // Restarts that follow each other within the hour are one story.
  let first: number | null = null
  for (const at of restarts) {
    if (first !== null && first - at > HOUR) break
    first = at
  }
  return first
}

/** How much later than `at` it may have begun: by the requests alone it is somewhere in the first bar that failed. */
export const looseBy = (b: Bars | null, at: number | null): number =>
  b && at !== null && failingNow(b)?.from === at ? b.every : 0

/**
 * Whether what fails now may have failed before a version came at `live`: more of the bar it came in failed than came
 * since, by how much fails since then; or too few came to know that. The bars prove that it didn't, and never that it
 * did: it may be worse at first than it is since. `from`: when the one before that version came; in one bar the two
 * can't be told apart.
 */
export function mayBefore(b: Bars, live: number, from: number): boolean {
  const [bad, i] = [failingNow(b), indexAt(b, live)]
  if (!bad || i === null) return false
  const at = startOf(b, i)
  // The first few of it may have been too few to be told of.
  if (bad.from > at && (!b.errors[i] || bad.from > at + b.every)) return false
  const [n, errors] = [sum(b.requests.slice(i + 1)), sum(b.errors.slice(i + 1))]
  return (
    bad.from < at ||
    from >= at ||
    n < 20 ||
    (errors / n) * b.requests[i] < 5 ||
    b.errors[i] / b.requests[i] > (errors / n) * ((at + b.every - live) / b.every + 0.2)
  )
}

// ── How an environment is ───────────────────────────────────────────────────

export type State = 'well' | 'failing' | 'back' | 'part' | 'waits' | 'going' | 'stopped' | 'empty' | 'unread'

export const WORD: Record<State, string> = {
  well: 'Well',
  failing: 'Failing',
  back: 'Came back',
  part: 'Partly up',
  waits: 'Waits for you',
  going: 'Going live',
  stopped: 'Stopped',
  empty: 'Nothing live yet',
  unread: 'Not known',
}
/** The worst first. */
export const WORST: readonly State[] = [
  'failing',
  'back',
  'waits',
  'part',
  'going',
  'stopped',
  'well',
  'empty',
  'unread',
]

const isGoing = (e: Env): boolean => e.latest?.status === 'queued' || e.latest?.status === 'in_progress'

/** iii cloud says `down` until its first look at a version: that is no failure yet. */
const isYoung = (e: Env): boolean => {
  const [live, seen] = [e.current?.finishedAt ?? null, e.health?.at ?? null]
  return live !== null && seen !== null && seen - live < 2 * MINUTE
}

/** How what serves is, whatever is on its way or waits. */
export type Serves = 'well' | 'failing' | 'part' | 'starting' | 'unread'
/**
 * `well` is only what is proven: its health was read, lately, all of it is up, and its requests don't fail. What
 * nobody read is `unread`, also where requests came in. `bars` is its day by the quarter of an hour when it was read,
 * else the hours of the summary.
 */
export function servesOf(e: Env, bars: Bars = e.bars): Serves {
  const h = e.health
  if (h?.looping.length || failingNow(bars)) return 'failing'
  if (h?.status !== 'healthy' && (e.starting || isYoung(e))) return 'starting'
  if (!h || h.old) return 'unread'
  if (h.status === 'degraded') return 'part'
  if (h.status !== 'healthy') return 'failing'
  // Up, and whether its requests fail nobody counted.
  return e.uncounted ? 'unread' : 'well'
}
/** All of it is up, by a look that is recent: of one that is `unread`, what is known of it all the same. */
export const isUp = (e: Env): boolean => e.health?.status === 'healthy' && !e.health.old

/** How it is, in one word: what serves, unless something waits for a person or is on its way. */
export function stateOf(e: Env, bars: Bars = e.bars): State {
  if (e.status === 'deleting') return 'stopped'
  // iii cloud gave up: it is off, and nobody turned it off.
  if (e.startFailure && !e.startFailure.retrying) return 'failing'
  if (e.status === 'stopped') return e.starting ? 'going' : 'stopped'
  const serves = e.current && servesOf(e, bars)
  if (serves === 'failing') return 'failing'
  if (e.latest?.status === 'needs_action') return 'waits'
  if (isGoing(e) || serves === 'starting') return 'going'
  return serves || 'empty'
}

/** What the one chosen had at a moment, and whether it was alone: `67 of 667 failed. Nobody else failed.` */
export function thenSaid(mine: Bars, others: readonly Bars[], at: number | null): string {
  const read = (b: Bars): { requests: number; errors: number } | null => {
    const i = at === null ? b.requests.length - 1 : indexAt(b, at)
    return isCounted(b) && i !== null && i >= 0 ? { requests: b.requests[i], errors: b.errors[i] } : null
  }
  const me = read(mine)
  const theirs = others.map(read)
  const failing = theirs.filter((o) => o && isBad(o.requests, o.errors)).length
  const rest = failing ? `${failing} more failed then.` : ''
  if (!me) return ['Nothing was counted here.', rest].filter((x) => x).join(' ')
  if (!me.errors) return [`${many(me.requests, 'request')}, none failed.`, rest].filter((x) => x).join(' ')
  return `${grouped(me.errors)} of ${grouped(me.requests)} failed. ${rest || (theirs.some((o) => !o) ? 'Nobody else that is counted failed.' : 'Nobody else failed.')}`
}

/** Whether anything was counted: a site of files is served elsewhere, and iii cloud counts none of its visits. */
export const isCounted = (b: Bars): boolean => b.asOf !== null && b.requests.some((n) => n > 0)

/** How tall a lane is: taller where more happens, and never too low to see. */
export function heightOf(requests: number, most: number, least = 24, tallest = 72): number {
  if (requests <= 0 || most <= 0) return least
  return Math.round(least + (tallest - least) * Math.sqrt(Math.min(1, requests / most)))
}

/** A moment worth a look, in one line: `courier fails since`, `shop had a bad hour at`. */
export interface Story {
  key: string
  envId: string
  text: string
  /** The time that ends the sentence. */
  at: number
  ongoing: boolean
}
/** What the day had, the ones that go on first, then the newest. `failing`: it does now, by whatever tells it. */
export function stories(
  all: readonly { env: Env; bars: Bars; began: number | null; failing: boolean }[],
  most = 3,
): Story[] {
  const out: Story[] = []
  for (const { env, bars, began, failing } of all) {
    const now = failingNow(bars)
    for (const bad of badStretches(bars)) {
      // Up to the newest count of one that fails nothing is over, however few requests that is.
      const ongoing = bad.from === now?.from || (failing && bad.to >= endOf(bars) - bars.every)
      const name = env.production ? env.project : `${env.project} ${env.name}`
      const long = bad.to - bad.from
      out.push({
        key: `${env.id}@${bad.from}`,
        envId: env.id,
        at: ongoing ? (began ?? bad.from) : bad.from,
        ongoing,
        text: ongoing
          ? `${name} fails since`
          : `${name} had a bad ${long < 45 * MINUTE ? 'moment' : long <= 90 * MINUTE ? 'hour' : 'time'} at`,
      })
    }
  }
  return out.sort((a, b) => Number(b.ongoing) - Number(a.ongoing) || b.at - a.at).slice(0, most)
}
