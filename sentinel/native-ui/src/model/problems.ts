/**
 * What needs a person now, and what doesn't. Only four things put a problem
 * in front of them: nobody has looked into it, it came back, its cause is
 * found with a fix nobody took, or a look at it broke off.
 */

import type { Activity, Brief, Look, Problem } from './api'
import { between, goingUntil, hoursOf, isGoing, lastHours, type Stretch, stretchOf } from './hours'
import { type Clock, midnight } from './time'

/** A fix that was sent to a chat from here: of which cause, and when. */
export type Sent = Readonly<Record<string, { cause: string; at: number }>>

/** A problem with what is going on with it. */
export interface Card {
  problem: Problem
  stretch: Stretch
  /** Errors in the last 24 hours, as the bars show them. */
  lately: number
  /** Errors since midnight. */
  today: number
  going: boolean
  back: boolean
  look: Look | undefined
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

export function cardOf(
  problem: Problem,
  activity: Activity | null,
  clock: Clock,
  looks: ReadonlyMap<string, Look>,
  sent: Sent,
  now: number,
): Card {
  const hours = hoursOf(activity, problem.id)
  const stretch = stretchOf(hours, problem)
  const { brief, link, backAt } = problem
  const mine = sent[problem.id]
  // One that came back after its fix was sent needs a person again.
  const after = (at: number) => backAt === null || at > backAt
  return {
    problem,
    stretch,
    lately: between(hours, lastHours(clock, now)[0].from, Number.POSITIVE_INFINITY),
    today: between(hours, midnight(clock, now), Number.POSITIVE_INFINITY),
    going: isOpen(problem) && isGoing(stretch, now),
    back: isOpen(problem) && backAt !== null,
    look: looks.get(problem.id),
    found: brief !== null && isFound(brief),
    taken:
      (link !== null && after(link.at)) || (!!mine && mine.cause === (brief?.investigationId ?? '') && after(mine.at)),
  }
}

export const isLooking = (c: Card): boolean => c.problem.status === 'investigating'

/** Whether a look ended and could not say why. */
export const gaveNothing = (c: Card): boolean =>
  !c.found && (c.problem.brief !== null || c.look?.status === 'completed' || c.look?.status === 'open')

export function needsYou(c: Card): boolean {
  if (!isOpen(c.problem) || !c.problem.relevant || isLooking(c) || c.taken) return false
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
  // A problem named in the cause of another goes under it, unless it has a cause of its own.
  const under = new Map<string, Card[]>()
  const placed = new Set<string>()
  for (const head of [...worth].sort(order)) {
    if (!head.found || isLooking(head) || placed.has(head.problem.id)) continue
    for (const id of head.problem.brief?.related ?? []) {
      const c = byId.get(id)
      if (!c || c === head || placed.has(id) || under.has(id) || c.found || isLooking(c)) continue
      placed.add(id)
      under.set(head.problem.id, [...(under.get(head.problem.id) ?? []), c])
    }
  }
  const rest = worth.filter((c) => !placed.has(c.problem.id)).sort(order)
  const needs = rest.filter(needsYou)
  const looking = rest.filter(isLooking)
  const last = (a: Card, b: Card) => b.problem.last - a.problem.last
  return {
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
      .sort((a, b) => near(b.problem) - near(a.problem) || last(a, b)),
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

/** The first moment after `now` at which one that is still going would be quiet; null when none is. */
export function nextQuiet(cards: readonly Card[], now: number): number | null {
  let first: number | null = null
  for (const c of cards) {
    const at = isOpen(c.problem) ? goingUntil(c.stretch) : null
    if (at !== null && at > now && (first === null || at < first)) first = at
  }
  return first
}

/** The last time one that a person hears of had an error; null when none ever did. */
export function quietSince(cards: readonly Card[]): Card | null {
  let last: Card | null = null
  for (const c of cards) {
    if (!c.problem.relevant || c.problem.status === 'ignored') continue
    if (!last || c.problem.last > last.problem.last) last = c
  }
  return last
}
