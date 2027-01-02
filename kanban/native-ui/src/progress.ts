/**
 * How a project and a milestone go, in the shapes the pieces draw and in
 * words: what is done of it, whether it lands in time, what waits, what
 * happened. Every number and date comes from the worker's answer. Pure: no
 * `iii`.
 */

import type { Block, Hue, IconName, RingArc, Part as RingPart, Tone } from '@iii-dev/native-ui'
import { type Calendar, calendar, type Day, dateOf, dayOf, isFirst, monthOf, nearOf } from './days'
import { plural, projectHue } from './format'
import type { Burn, Counts, Milestone, Need, Overview, ProjectRow, Recent } from './overview'
import { PARTS } from './overview'

/** How something goes: its words, their tone and their mark, so that the colour never says it alone. */
export interface Health {
  text: string
  tone: Tone
  icon: IconName
  /** The same where there is a cell for it, when `text` is long. */
  short?: string
}

const late = (text: string): Health => ({ text, tone: 'attention', icon: 'triangle-alert' })
const good = (text: string): Health => ({ text, tone: 'success', icon: 'circle-check' })
const calm = (text: string, short?: string): Health => ({ text, tone: 'muted', icon: 'clock', ...(short && { short }) })

const days = (n: number) => plural(n, 'day')

/** `4 days late`, `1 day early`, `on time`: from the days between the due one and the one it lands. */
export const offWords = (off: number) => (off > 0 ? `${days(off)} late` : off < 0 ? `${days(-off)} early` : 'on time')
const offHealth = (off: number): Health => (off > 0 ? late : good)(off ? offWords(off) : 'On time')

const MISSING: Record<string, string> = {
  no_milestones: 'No milestones yet',
  no_open_milestone: 'No open milestone',
  empty_milestone: 'A milestone has no tickets',
  no_pace: 'No pace yet',
  no_due: 'No due date yet',
}

export function projectHealth({ state, counts }: Pick<ProjectRow, 'state' | 'counts'>): Health {
  switch (state.code) {
    case 'late':
      return offHealth(state.days)
    case 'early':
      return offHealth(-state.days)
    case 'on_time':
      return offHealth(0)
    case 'done':
      return good('All done')
    case 'quiet':
      return calm(`Quiet for ${days(state.quiet_days)}`)
    default:
      if (!counts.total) return calm('No tickets yet')
      return calm(
        MISSING[state.why] ?? 'No date yet',
        state.why === 'empty_milestone' ? 'An empty milestone' : undefined,
      )
  }
}

export interface When {
  calendar: Calendar
  today: Day
}
export function whenOf(o: Pick<Overview, 'offsets' | 'now'>): When {
  const days = calendar(o.offsets)
  return { calendar: days, today: days.day(o.now) }
}

/** The date an instant of the worker's ends, in words. */
export const endWords = (when: When, at: number) => dateOf(when.calendar.endsAt(at), when.today)

/** Those there is room for: of more than `most`, the first completed ones are left out, then the last. */
export function fitting(all: readonly Milestone[], most: number): Milestone[] {
  let over = all.length - most
  return all.filter((m) => !(m.state === 'completed' && over-- > 0)).slice(0, most)
}

export function milestoneHealth(m: Milestone, when: When): Health {
  if (m.state === 'completed') {
    const at = m.completed_at
    const done = at === null ? 'Done' : `Done ${dateOf(when.calendar.day(at), when.today)}`
    const again = `${m.reopened} open again`
    return m.reopened ? calm(`${done}, ${again}`, again) : good(done)
  }
  if (m.state === 'ready') return good('Ready to complete')
  if (m.off_days !== null) return offHealth(m.off_days)
  if (!m.counts.total) return calm('No tickets yet')
  return calm(m.due === null ? 'No due date' : 'No pace yet')
}

/** What is said of a milestone wherever it is drawn: how much is done, its days, and how it goes. */
export function milestoneSaid(m: Milestone, when: When) {
  const day = (word: string, at: number | null) => (at === null ? '' : `${word} ${endWords(when, at)}`)
  const count = `${m.counts.done} of ${m.counts.total}`
  const [due, lands, health] = [day('Due', m.due), day('Lands', m.lands), milestoneHealth(m, when)]
  return {
    count,
    label: `${m.name}, ${count} done`,
    health,
    due,
    lands,
    /** What a screen reader says of its road; empty when there is none to draw. */
    road: m.state === 'completed' || !(due || lands) ? '' : [due, lands, health.text].filter(Boolean).join(', '),
  }
}

/** `Signed payloads, 7 of 12 done, due Dec 20, 2 days late`: for who hears it. */
export function milestoneWords(m: Milestone, when: When): string {
  const { label, due, health } = milestoneSaid(m, when)
  return [label, m.state === 'completed' ? '' : due.replace('D', 'd'), health.text].filter(Boolean).join(', ')
}

/** The parts in their one order, with what stays to do left as the track. */
export const partsOf = (c: Counts): RingPart[] =>
  PARTS.filter((p) => p !== 'todo' && c[p] > 0).map((state) => ({ state, value: c[state] }))

/** All of it is 100 %, and only all of it. */
export const percentOf = (c: Counts): number =>
  c.total ? Math.min(c.done === c.total ? 100 : 99, Math.round((c.done / c.total) * 100)) : 0

/** The arcs a Ring draws at most (limits.maxRingArcs). */
export const MOST_ARCS = 24

/**
 * A milestone is as long as its tickets. Past the most there are arcs for, the first completed ones are left out, then
 * the open ones before the last: that one says when the project lands.
 */
export function arcsOf(milestones: readonly Milestone[], when: When): RingArc[] {
  let extra = milestones.length - MOST_ARCS
  const shown = milestones.filter((m) => extra <= 0 || m.state !== 'completed' || extra-- <= 0)
  const drawn = shown.length > MOST_ARCS ? [...shown.slice(0, MOST_ARCS - 1), ...shown.slice(-1)] : shown
  return drawn.map((m) => ({
    id: m.id,
    label: milestoneWords(m, when),
    parts: partsOf(m.counts),
    total: Math.max(1, m.counts.total),
    ...(m.n > 0 && m.n < 1000 && { n: m.n }),
  }))
}

/** The blocks of a row at most (limits.maxBlocks); with more tickets than that a bar says it. */
export const MOST_BLOCKS = 64

export const blocksOf = (m: Milestone): Block[] | null =>
  m.tickets?.length && m.tickets.length <= MOST_BLOCKS
    ? m.tickets.map((t) => ({
        id: t.id,
        state: t.stage,
        label: [t.title, t.ask ? 'waits for you' : t.live ? 'worked on now' : ''].filter(Boolean).join(', '),
        ...(t.ask && { ask: true }),
        ...(t.live && { live: true }),
      }))
    : null

/** The milestone it is about now: the first that isn't completed. */
export const currentOf = (p: ProjectRow): Milestone | undefined => p.milestones.find((m) => m.state !== 'completed')

export const hueOfProject = (p: Pick<ProjectRow, 'color'> | undefined): Hue => projectHue(p?.color)

/** A pace a person would say: `5 a week`, `0.5 a week`. */
export const paceWords = (pace: number) => `${pace >= 10 ? Math.round(pace) : Math.round(pace * 10) / 10} a week`

// ── For you ─────────────────────────────────────────────────────────────────

/** `2 ask, 1 is ready, 1 is yours`. */
export function needWords(needs: readonly Pick<Need, 'kind'>[]): string {
  const n = (kind: Need['kind']) => needs.filter((x) => x.kind === kind).length
  const [ask, ready, yours] = [n('ask'), n('ready'), n('yours')]
  const words = [
    ask && `${ask} ${ask === 1 ? 'asks' : 'ask'}`,
    ready && `${ready} ${ready === 1 ? 'is' : 'are'} ready`,
    yours && `${yours} ${yours === 1 ? 'is' : 'are'} yours`,
  ]
  return words.filter(Boolean).join(', ')
}

/** What stands over a thing that waits: `Backend Engineer asks`, `Ready for you`, `Yours, due Friday`. */
export function needTitle(need: Need, who: string, today: Day): string {
  if (need.kind === 'ask') return `${who} asks`
  if (need.kind === 'ready') return 'Ready for you'
  const day = dayOf(need.due)
  if (day === null) return 'Yours'
  return day < today ? `Yours, ${offWords(today - day)}` : `Yours, due ${nearOf(day, today)}`
}

/** The same where only so many `letters` have room, which never cuts who, or the day: `Asks you`, `Yours, Fri`. */
export function needBrief(need: Need, who: string, today: Day, letters: number): string {
  const whole = needTitle(need, who, today)
  if (whole.length <= letters) return whole
  if (need.kind === 'ask') return 'Asks you'
  if (need.kind === 'ready') return 'Ready'
  const day = dayOf(need.due)
  if (day === null) return 'Yours'
  if (day < today) return `Yours, ${today - day}d late`
  const near = nearOf(day, today)
  // A weekday by its first letters; a day of another year by its month.
  return `Yours, ${near.endsWith('day') && near !== 'today' ? near.slice(0, 3) : near.replace(/ \d+,/, '')}`
}

/** What happened, before the title of what it happened to. */
const DID: Record<string, string> = {
  done: 'finished',
  review: 'moved to review',
  asked: 'asked you on',
  answered: 'answered on',
  created: 'added',
  milestone: 'completed',
}
/** The same after the title. */
const DID_IT: Record<string, string> = {
  done: 'finished it',
  review: 'moved it to review',
  asked: 'asked you',
  answered: 'answered',
  created: 'added it',
  milestone: 'completed it',
}
export const didWords = (r: Pick<Recent, 'kind'>, who: string, after = false) =>
  `${who} ${(after ? DID_IT : DID)[r.kind] ?? (after ? 'changed it' : 'changed')}`

/** `2 less than last`: this week beside the one before. */
export function weekWords(now: number, before: number): string {
  if (now === before) return now ? 'as many as last' : 'none last week either'
  return now > before ? `${now - before} more than last` : `${before - now} less than last`
}

/** How full the day of `n` is, against the days it had: one great day doesn't pale all the others. */
export function levels(byDay: readonly number[]): (n: number) => number {
  const some = byDay.filter((n) => n > 0).sort((a, b) => a - b)
  const top = Math.max(3, some[Math.floor((some.length - 1) * 0.95)] ?? 0)
  return (n) => (n <= 0 ? 0 : Math.max(0.2, Math.min(1, n / top)))
}

// ── Will it land? ───────────────────────────────────────────────────────────

export interface Curve {
  scope: number[]
  done: number[]
  scopeAhead: number[]
  ahead: (number | null)[]
  low: number[]
  high: number[]
  /** The date of each point. */
  labels: string[]
  ticks: { x: number; label: string }[]
  /** Where a day stands among the points. */
  at: (day: Day) => number
}

/** A point is a day while they are at most this many; past it, every second one, every third… */
const MOST_POINTS = 120

/** The points of a project's chart: up to today, then on at its pace until all is done and past the day it is due. */
export function curveOf(burn: Burn, due: number | null, when: When): Curve {
  const { calendar, today } = when
  const back = burn.scope.length - 1
  const all = burn.scope[back]
  const dueIn = due === null ? 0 : calendar.endsAt(due) - today
  // To the day it is due, or lands at the latest, with a little room after it.
  const reach = Math.min(365, Math.max(dueIn, burn.ahead.length - 1, 0))
  const further = reach ? reach + Math.max(2, Math.round((back + reach) * 0.06)) : 0
  const step = Math.max(1, Math.ceil((back + further) / MOST_POINTS))
  // Backwards from today, so that today is a point.
  const past = Array.from({ length: Math.floor(back / step) + 1 }, (_, i) => back - i * step).reverse()
  const next = Array.from({ length: Math.ceil(further / step) }, (_, i) => (i + 1) * step)
  const value = (line: readonly number[], d: number) => line[d] ?? all
  const over = burn.ahead.findIndex((n) => n >= all)
  const first = today - (past.length - 1) * step
  const points = past.length + next.length
  const at = (day: Day) => (day - first) / step
  const ticks: Curve['ticks'] = []
  for (let day = first; day <= first + (points - 1) * step; day++)
    if (isFirst(day)) ticks.push({ x: at(day), label: monthOf(day) })
  // A young project whose days are all of one month.
  if (!ticks.length) ticks.push({ x: 0, label: dateOf(first, today) })
  return {
    scope: past.map((d) => burn.scope[d]),
    done: past.map((d) => burn.done[d]),
    scopeAhead: next.map(() => all),
    // Once all is done the line has arrived.
    ahead: next.map((d) => (!burn.ahead.length || (over >= 0 && d - step >= over) ? null : value(burn.ahead, d))),
    low: burn.ahead.length ? next.map((d) => value(burn.low, d)) : [],
    high: burn.ahead.length ? next.map((d) => value(burn.high, d)) : [],
    labels: Array.from({ length: points }, (_, i) => dateOf(first + i * step, today)),
    ticks,
    at,
  }
}
