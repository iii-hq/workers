/** Requests over time: what a stretch of a day says, when something began, and what a moment held. */

import type { Bars, Env, Vitals } from './api'
import { isBackAgain } from './versions'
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
 * what fails for some minutes gives way to a count as old as its own too. `close`: by the hour alone nobody can tell a
 * version that just came from what failed before it. Its own is right until it had its turn to be read again; where it
 * can't be read, what the projects see failing is failing.
 */
export function dayOf(
  own: Own | undefined,
  all: Bars,
  now: () => number,
  close = false,
): readonly [bars: Bars, counted: boolean] {
  const mine = own?.value
  if (!own || !mine || mine.asOf === null) return [mine ?? all, true]
  const later = laterIn(mine, all)
  if (!own.error && later <= 0) return [mine, true]
  const age = now() - (own.at ?? 0)
  const lost = !!own.error && age > LOST
  if (close && later > 0 && age <= 6 * MINUTE && (!own.error || !failingNow(all))) return [mine, true]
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
    // A few requests that worked in the newest stretch are not yet a recovery, nor are more where as many still fail.
    const few = i === b.requests.length - 1 && (b.requests[i] < 20 || b.errors[i] * 20 >= b.requests[i])
    if (b.requests[i] && !few) return null
  }
  const hour = -hourly(b)
  const most = isMost(sum(b.requests.slice(hour)), sum(b.errors.slice(hour)))
  return most || endOf(b) - last.to <= Math.max(2 * b.every, 30 * MINUTE) ? last : null
})

/** iii cloud reads the counters every five minutes, and spreads evenly what came between two readings. */
const READING = 5 * MINUTE
/** iii cloud counts by the quarter of an hour: the finest there is. */
const QUARTER = 15 * MINUTE
/** What the counts say of the version that serves, apart from what came before it. */
export interface Now {
  /** What fails now, by its own counts alone where it has some; null: nothing does, or nobody can say yet. */
  bad: Bad | null
  /** What failed until it came, while it has no whole count of its own. */
  was: Bad | null
  /** When the first one is over; null: it has one, or nothing failed when it came, or nobody comes. */
  due: number | null
  /** Nobody came since then, for a whole count: it failed until this version came, and no request says how it does. */
  quiet: number | null
  /** That it fails is told by the time alone, and by no count of its own. */
  guess: boolean
}
/**
 * What fails now, and whether the version that came at `live` has to do with it: only by the time, and never a word on
 * whose fault it is. The stretch it came in has the one before it too, and says nothing of it alone. Where nothing
 * failed before that stretch the two can't be told apart, and it is said as it is counted; `wentBack`: but somebody
 * went back for what failed already.
 */
export function ownOf(b: Bars, live: number | null, wentBack = false): Now {
  const now = failingNow(b)
  const told = (bad: Bad | null, guess = false): Now => ({ bad, was: null, due: null, quiet: null, guess })
  if (live === null || live <= b.from) return told(now)
  const start = (at: number, step: number, round = Math.floor) => b.from + round((at - b.from) / step) * step
  // Its own begin with the first stretch that no reading reaches into which has some from before it.
  const [came, first, asOf] = [start(live, b.every), start(live + READING, b.every, Math.ceil), b.asOf ?? 0]
  if (now && now.from >= first) return told(now)
  const failed = (from: number): Bad | null => {
    if (!now) return null
    const part = slice(b, from, Math.max(first, now.to))
    return { ...now, requests: sum(part.requests), errors: sum(part.errors) }
  }
  // It needs no whole count to be seen to fail, only to be seen to work.
  const own = failed(first)
  if (own?.errors && isFailing(own)) return told(own)
  const has = (upTo: number) => b.requests.some((n, i) => n > 0 && startOf(b, i) >= first && startOf(b, i + 1) <= upTo)
  if (has(asOf)) return told(null)
  // Where not one request got through in the stretch it came in, none of its own did, if there were enough to say so.
  // Once nobody came for a quarter of an hour, those before it needn't have come evenly either.
  const none = !has(Number.POSITIVE_INFINITY)
  const step = Math.min(b.every, QUARTER)
  const all = none && asOf < first + step ? failed(came) : null
  if (
    all &&
    all.errors >= all.requests &&
    (all.requests * (Math.min(asOf, first) - live)) / (Math.min(asOf, first) - came) >= 20
  )
    return told(all, true)
  const until = (to: number): Bad | null => failingNow(slice(b, b.from, to))
  const was =
    now && (now.from < came || asOf <= live || wentBack)
      ? now
      : (until(came) ?? (wentBack ? until(came + b.every) : null))
  if (!was) return told(now)
  if (none && asOf >= first + b.every) return { ...told(null), was, quiet: first }
  const quarter = start(live + READING, step, Math.ceil)
  // Of an hour that has both, nobody can say more than that once a quarter of it is its own.
  if (b.every > step && asOf >= quarter + step) return told(now)
  return { ...told(null), was, due: Math.max(quarter, start(asOf, step)) + step }
}
/** The same of an environment: its version came when it did, and may be an older one again. */
export const ownIn = (e: Env, bars: Bars = e.bars): Now => ownOf(bars, liveOf(e), isBackAgain(e.current))

/**
 * When it began: the first restart around the first failing stretch says it
 * to the second, else the stretch's own start. Without requests, the first of
 * the restarts that led here. null: nothing says when, or the restarts
 * aren't answered yet (`undefined`): a first guess would name another version.
 * `e`: the version that serves there came at a time. What was over by then isn't
 * what goes on now, unless each count since says so too. `until`: what failed until then.
 */
export function beganAt(
  b: Bars | null,
  vitals: Vitals | null | undefined,
  e: Env | null = null,
  until = false,
): number | null {
  if (vitals === undefined) return null
  const bad = b && (e ? ownIn(e, b)[until ? 'was' : 'bad'] : failingNow(b))
  const live = (e && liveOf(e)) ?? 0
  const restarts = (vitals?.events ?? [])
    .filter((x) => x.type !== 'scale' && (until || bad || x.at >= live))
    .map((x) => x.at)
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

/**
 * `changed`: it failed until the version that serves came, and nobody can say yet how that one does. `quiet`: nor can
 * they after its first whole count, for nobody came.
 */
export type State =
  | 'well'
  | 'failing'
  | 'changed'
  | 'quiet'
  | 'back'
  | 'part'
  | 'waits'
  | 'going'
  | 'stopped'
  | 'empty'
  | 'unread'

export const WORD: Record<State, string> = {
  well: 'Well',
  failing: 'Failing',
  changed: 'Just changed',
  quiet: 'Quiet',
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
  'changed',
  'back',
  'waits',
  'part',
  'going',
  'stopped',
  'quiet',
  'well',
  'empty',
  'unread',
]

const isGoing = (e: Env): boolean => e.latest?.status === 'queued' || e.latest?.status === 'in_progress'

/** When what serves came. */
export const liveOf = (e: Env): number | null => e.current?.finishedAt ?? null
/** How long what serves had been there when iii cloud last looked; below 0: it looked at the one before. */
const seenFor = (e: Env): number => (e.health?.at ?? Number.POSITIVE_INFINITY) - (liveOf(e) ?? 0)
/** iii cloud says `down` until its first look at a version: that is no failure yet. */
const isYoung = (e: Env): boolean => seenFor(e) < 2 * MINUTE
/** The workers that keep restarting, by a look at the version that serves. */
export const loopingIn = (e: Env): readonly string[] => (seenFor(e) < 0 ? [] : (e.health?.looping ?? []))

/** A version came at about the time of a bad hour: only its day by the quarter of an hour can say which of them it was. */
export function isClose(e: Env): boolean {
  const live = liveOf(e)
  return (
    live !== null &&
    endOf(e.bars) - live < 2 * HOUR &&
    badStretches(e.bars).some((s) => s.from < live && s.to > live - HOUR)
  )
}

/** What nobody can say yet of a version that just came. */
export interface Fresh {
  /** What there is instead, in a sentence. */
  says: string
  /** When the first whole count of its own is over; null: iii cloud only has to look at its workers again. */
  due: number | null
  /** It is over by iii cloud's own clock, and the count isn't here yet. */
  late: boolean
  /** Nobody came since then. */
  quiet: number | null
}
/** `not counted yet`, beside its name. */
export const yetText = (f: Fresh | null): string =>
  f?.quiet ? 'no request counted yet' : `not ${f?.due ? 'counted' : 'looked at'} yet`
/** It failed until what serves came, and there is no word of that one yet. */
export function freshOf(e: Env, bars: Bars = e.bars, { due, quiet } = ownIn(e, bars)): Fresh | null {
  const live = liveOf(e)
  if (quiet !== null && !e.uncounted)
    return { says: 'No request was counted since. Whether it works isn’t known.', due: null, late: false, quiet }
  if (live !== null && due !== null && !e.uncounted) {
    const says = (bars.asOf ?? 0) <= live ? 'What is counted is from before it.' : 'No whole count is its own yet.'
    return { says, due, late: (e.health?.at ?? 0) >= due, quiet: null }
  }
  return e.health?.looping.length && !e.health.old && !loopingIn(e).length
    ? {
        says: 'What was seen of its workers is from before it. iii cloud looks at them every minute.',
        due: null,
        late: false,
        quiet: null,
      }
    : null
}

/** How what serves is, whatever is on its way or waits. */
export type Serves = 'well' | 'failing' | 'changed' | 'quiet' | 'part' | 'starting' | 'unread'
/**
 * `well` is only what is proven: its health was read, lately, all of it is up, and its requests don't fail. What
 * nobody read is `unread`, also where requests came in. `bars` is its day by the quarter of an hour when it was read,
 * else the hours of the summary.
 */
export function servesOf(e: Env, bars: Bars = e.bars): Serves {
  const h = e.health
  const own = ownIn(e, bars)
  if (own.bad || loopingIn(e).length) return 'failing'
  const is = freshOf(e, bars, own)
  const fresh = is && (is.quiet ? 'quiet' : 'changed')
  if (h?.status !== 'healthy' && (e.starting || isYoung(e))) return fresh ?? 'starting'
  // Quiet is said of one that is up: of one that nobody looked at it would hide that it may be down.
  if (!h || h.old) return fresh === 'changed' ? fresh : 'unread'
  if (h.status === 'degraded') return 'part'
  if (h.status !== 'healthy') return 'failing'
  if (fresh) return fresh
  // Up, and whether its requests fail nobody counted.
  return e.uncounted ? 'unread' : 'well'
}
/** All of it is up, by a look that is recent: of one that is `unread`, what is known of it all the same. */
export const isUp = (e: Env): boolean => e.health?.status === 'healthy' && !e.health.old

/** How it is, in one word: what serves, unless something waits for a person or is on its way. */
export function stateOf(e: Env, bars: Bars = e.bars, how: (e: Env, bars: Bars) => Serves = servesOf): State {
  if (e.status === 'deleting') return 'stopped'
  // iii cloud gave up: it is off, and nobody turned it off.
  if (e.startFailure && !e.startFailure.retrying) return 'failing'
  if (e.status === 'stopped') return e.starting ? 'going' : 'stopped'
  const serves = e.current && how(e, bars)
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
    const now = ownIn(env, bars).bad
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
