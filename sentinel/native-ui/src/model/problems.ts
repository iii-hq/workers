/**
 * What needs a person now, and what doesn't. Only four things put a problem
 * in front of them: nobody has looked into it, it came back, its cause is
 * found with a fix nobody took, or a look at it broke off.
 */

import type { Activity, Brief, Look, Problem } from './api'
import { between, calmFrom, hasStopped, hoursOf, isGoing, lastHours, type Stretch, stretchOf } from './hours'
import { type Clock, midnight } from './time'

/** A fix that was sent to a chat from here: of which cause, and when. */
export type Sent = Readonly<Record<string, { cause: string; at: number }>>

/**
 * Whether sentinel reads the errors now, and since when without a break;
 * null for what it did not say. Only while it reads does no error mean none.
 */
export interface Watch {
  on: boolean | null
  since: number | null
  /** When it last lost an error; null when it knows of none. */
  lost: number | null
}

export const UNSURE: Watch = { on: null, since: null, lost: null }

/** From when on it is known that what is not here did not happen: never, while nobody says that it reads. */
export const knownFrom = (w: Watch, read: Activity | null): number =>
  w.on === true && w.since !== null && read ? Math.max(w.since, read.from) : Number.POSITIVE_INFINITY

/** Whether every error after `at` was read. */
export const sawAll = (w: Watch, at: number): boolean =>
  w.on === true && w.since !== null && Math.max(w.since, w.lost ?? 0) <= at

/** What every card of one reading is made with. */
export interface Around {
  day: Activity | null
  clock: Clock
  looks: ReadonlyMap<string, Look>
  /** Every look was read: a problem without one had none. */
  allLooks: boolean
  sent: Sent
  /** The worker's present. */
  now: number
  watch: Watch
  /** The workers whose errors it was told not to read, and since when it reads those it was told not to before. */
  ignored: readonly string[]
  heard: ReadonlyMap<string, number>
}

/** A problem with what is going on with it. */
export interface Card {
  problem: Problem
  stretch: Stretch
  /** Errors in the last 24 hours, as the bars show them. */
  lately: number
  /** Errors since midnight. */
  today: number
  going: boolean
  /** It is known that it went quiet: its pace says so, and it was read without a break since its last error. */
  stopped: boolean
  /** Its worker's errors are not read any more: whether it goes on, or comes back, is not known. */
  ignored: boolean
  /** Since when its worker's errors are read. */
  watch: Watch
  back: boolean
  look: Look | undefined
  /** It is known that nobody looked into it. */
  unlooked: boolean
  /** The agent said why, and it is worth reading. */
  found: boolean
  /** Its fix is somewhere: linked to it, or sent to a chat. */
  taken: boolean
}

export interface Today {
  needs: Card[]
  looking: Card[]
  /** Those that came with another one, by what the agent said. */
  with: { head: Card; rows: Card[] }[]
  also: Card[]
  /** Open and not worth a person: closed tabs, bad arguments. */
  noise: Card[]
  silenced: Card[]
  closed: Card[]
  /** Open, failing now or back, and asking for nobody: while there is one, it is not quiet. */
  restless: Card[]
}

export const isOpen = (p: Problem): boolean =>
  p.status === 'new' || p.status === 'investigating' || p.status === 'diagnosed' || p.status === 'regressed'

/** Whether an agent's answer says why. With no cause to name, what it proposes is how to look again. */
export const isFound = (cause: Pick<Brief, 'category' | 'confidence'> & { hasFix: boolean }): boolean =>
  cause.category !== 'unknown' && (cause.hasFix || cause.confidence !== 'low')

/** The latest look at each problem. */
export function latestLooks(looks: readonly Look[]): Map<string, Look> {
  const latest = new Map<string, Look>()
  for (const look of looks) {
    const known = latest.get(look.problemId)
    if (!known || look.startedAt > known.startedAt) latest.set(look.problemId, look)
  }
  return latest
}

export function cardsOf(problems: readonly Problem[], around: Around): Card[] {
  const { day, clock, looks, sent, now, watch } = around
  const unread = new Set(around.ignored)
  // The same for all of them.
  const [lastDay, today] = [lastHours(clock, now)[0].from, midnight(clock, now)]
  return problems.map((problem) => {
    const hours = hoursOf(day, problem.id)
    const stretch = stretchOf(hours, problem)
    const { brief, link, backAt } = problem
    const ignored = unread.has(problem.worker)
    // Nothing is known of an ignored worker, nor of the time it was one.
    const since = ignored || watch.since === null ? null : Math.max(watch.since, around.heard.get(problem.worker) ?? 0)
    const read = { ...watch, since }
    const mine = sent[problem.id]
    const look = looks.get(problem.id)
    // One that came back after its fix was sent needs a person again.
    const after = (at: number) => backAt === null || at > backAt
    return {
      problem,
      stretch,
      lately: between(hours, lastDay, Number.POSITIVE_INFINITY),
      today: between(hours, today, Number.POSITIVE_INFINITY),
      // While it reads nothing, nobody knows what goes on.
      going: isOpen(problem) && !ignored && watch.on !== false && isGoing(stretch, now),
      stopped: hasStopped(stretch, now) && sawAll(read, problem.last),
      ignored,
      watch: read,
      back: isOpen(problem) && backAt !== null,
      look,
      unlooked: around.allLooks && !look && brief === null && !problem.hasCause,
      found: brief !== null && isFound(brief),
      taken:
        (link !== null && after(link.at)) ||
        (!!mine && mine.cause === (brief?.investigationId ?? '') && after(mine.at)),
    }
  })
}

export const isLooking = (c: Card): boolean => c.problem.status === 'investigating'

/** Whether its agent stands still: it asked for something, and a person has to answer in the conversation. */
export const asksYou = (c: Card): boolean => isLooking(c) && c.look?.status === 'running' && c.look.asks

/** Whether a look ended and could not say why. */
export const gaveNothing = (c: Card): boolean =>
  !c.found && (c.problem.brief !== null || c.look?.status === 'completed' || c.look?.status === 'open')

export function needsYou(c: Card): boolean {
  if (!isOpen(c.problem) || isLooking(c) || c.taken) return false
  if (c.back) return true
  if (c.found) return c.problem.brief?.hasFix === true
  return !gaveNothing(c)
}

/** The one still going first, then the one that came back, then the latest. */
const order = (a: Card, b: Card) =>
  Number(b.going) - Number(a.going) || Number(b.back) - Number(a.back) || b.problem.last - a.problem.last

export function today(cards: readonly Card[]): Today {
  const open = cards.filter((c) => isOpen(c.problem))
  const worth = open.filter((c) => c.problem.relevant)
  const byId = new Map(worth.map((c) => [c.problem.id, c]))
  // A problem named in the cause of another goes under it, unless it has a cause of its own, or came back: that is
  // later than what the cause says of it.
  const under = new Map<string, Card[]>()
  const placed = new Set<string>()
  for (const head of [...worth].sort(order)) {
    if (!head.found || isLooking(head) || placed.has(head.problem.id)) continue
    for (const id of head.problem.brief?.related ?? []) {
      const c = byId.get(id)
      if (!c || c === head || placed.has(id) || under.has(id) || c.found || c.back || isLooking(c)) continue
      placed.add(id)
      under.set(head.problem.id, [...(under.get(head.problem.id) ?? []), c])
    }
  }
  const rest = worth.filter((c) => !placed.has(c.problem.id)).sort(order)
  const needs = rest.filter(needsYou)
  const looking = rest.filter(isLooking)
  const last = (a: Card, b: Card) => b.problem.last - a.problem.last
  const told = new Set([...needs, ...looking])
  return {
    restless: open.filter((c) => (c.going || c.back) && !told.has(c)).sort(order),
    needs,
    looking,
    with: [...needs, ...looking, ...rest.filter((c) => !needsYou(c) && !isLooking(c))].flatMap((head) => {
      const rows = under.get(head.problem.id)
      return rows ? [{ head, rows: rows.sort((a, b) => a.stretch.since - b.stretch.since) }] : []
    }),
    also: rest.filter((c) => !needsYou(c) && !isLooking(c)),
    noise: open.filter((c) => !c.problem.relevant).sort(last),
    silenced: cards
      .filter((c) => c.problem.status === 'ignored')
      // One of an ignored worker does not come back: it goes after those that can.
      .sort((a, b) => Number(a.ignored) - Number(b.ignored) || near(b.problem) - near(a.problem) || last(a, b)),
    closed: cards
      .filter((c) => c.problem.status === 'resolved')
      .sort((a, b) => (b.problem.closedAt ?? 0) - (a.problem.closedAt ?? 0)),
  }
}

/** How far a silence is gone, 0 to 1; 0 for one that does not count errors. */
export function near(p: Problem): number {
  const s = silence(p)
  return s ? s.done / s.of : 0
}

/** `43 of 50`: the errors since a silence that ends after some; null for another rule. */
export function silence(p: Problem): { done: number; of: number; left: number } | null {
  if (p.status !== 'ignored' || p.rule?.kind !== 'occurrences' || !p.from) return null
  const done = Math.min(p.rule.count, Math.max(0, p.count - p.from.count))
  return { done, of: p.rule.count, left: p.rule.count - done }
}

/** The first moment after `now` at which one that failed lately would be quiet; null when all are. */
export function nextQuiet(cards: readonly Card[], now: number): number | null {
  let first: number | null = null
  for (const c of cards) {
    const at = isOpen(c.problem) ? calmFrom(c.stretch) : 0
    if (at > now && (first === null || at < first)) first = at
  }
  return first
}

/** The last one that failed, of those a person hears of; null when there is none. */
export function quietSince(cards: readonly Card[]): Card | null {
  let last: Card | null = null
  for (const c of cards) {
    if (!c.problem.relevant || c.problem.status === 'ignored') continue
    if (!last || c.problem.last > last.problem.last) last = c
  }
  return last
}
