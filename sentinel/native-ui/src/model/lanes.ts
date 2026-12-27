/** The problems as lanes over one axis of time: when each came, which began together, and how many there were in all. */

import type { Hue, TimelineHighlight, TimelineTrack, Tone } from '@iii-dev/native-ui'
import type { Activity, Hours } from './api'
import { between, dailyOf, hoursOf, spread, stretchOf } from './hours'
import { type Card, knownFrom, type Today } from './problems'
import { type Clock, clockTime, count, DAY, daysAway, HOUR, MINUTE, midnight, parts, WEEKDAYS } from './time'
import { ruleSaid, sinceText, upper, words } from './words'

export const RANGES = ['6 h', 'Today', '7 days'] as const
export type Range = 0 | 1 | 2

export interface Window {
  from: number
  to: number
  /** How long each bar under the lanes is. */
  step: number
  per: string
}

/** The axis of a range. It ends a little after now, so that what goes on is seen to go on. */
export function windowOf(range: Range, clock: Clock, now: number, narrow = false): Window {
  const hour = (at: number) => at - ((at - midnight(clock, at)) % HOUR)
  const day = midnight(clock, now)
  if (range === 2)
    return { from: midnight(clock, now, -6), to: midnight(clock, now, 1), step: 6 * HOUR, per: '6 hours' }
  if (range === 1 && !narrow) {
    return {
      from: day,
      to: Math.min(midnight(clock, now, 1), hour(now) + 2 * HOUR),
      step: 30 * MINUTE,
      per: 'half hour',
    }
  }
  const half = Math.floor((now - day) / (30 * MINUTE)) * 30 * MINUTE + day
  const from = half - 5.5 * HOUR
  // On a phone the lanes are short: the last hours of today, the ones before are in a word at the end.
  return { from: narrow ? Math.max(day, from) : from, to: half + HOUR, step: 10 * MINUTE, per: '10 minutes' }
}

/** A mark that stands for the errors this near each other; closer than that they would be drawn as one box anyway. */
const grain = (w: Window) => (w.to - w.from) / 400

function marksOf(h: Hours, w: Window, now: number): { at: number; for?: number }[] {
  if (!h.times) {
    // Only whole hours are known: a box as long as its hour, up to now.
    return h.hours
      .filter((x) => x.at + HOUR > w.from && x.at < w.to)
      .map((x) => ({ at: x.at, for: Math.max(0, Math.min(HOUR, now - x.at)) }))
  }
  const marks: { at: number; for?: number }[] = []
  for (const t of h.times) {
    if (t < w.from || t >= w.to) continue
    const last = marks[marks.length - 1]
    if (last && t - (last.at + (last.for ?? 0)) <= grain(w)) last.for = t - last.at
    else marks.push({ at: t })
  }
  return marks
}

/** `At 03:00`, `Last Wed 03:01`: why a lane is empty. */
function noteOf(last: number, clock: Clock, now: number): string {
  const time = clockTime(clock, last).slice(0, 5)
  const days = daysAway(clock, last, now)
  if (days === 0) return `At ${time}`
  return days > -7 ? `Last ${WEEKDAYS[parts(clock, last).weekday]} ${time}` : `Last ${sinceText(clock, last, now)}`
}

export interface Lanes {
  window: Window
  /** Every one that was asked for, those without room for a lane too. */
  cards: Card[]
  tracks: TimelineTrack[]
  highlights: TimelineHighlight[]
  /** The ones that began one after the other. */
  together: { ids: string[]; from: number; to: number } | null
  /** `known`: every error of it was read; `ahead`: it is still to come. */
  bars: {
    from: number
    to: number
    n: number
    known: boolean
    ahead: boolean
    tone: Tone
    in: { card: Card; n: number }[]
  }[]
}

/** The most lanes an app draws. */
export const LANES = 64

/** Every problem worth a lane, in the order the first page has them: `lanesOf` draws the first `LANES`. */
export function laneCards(view: Today, silenced: boolean): Card[] {
  const kin = view.with.flatMap((w) => w.rows)
  return [...view.needs, ...view.looking, ...kin, ...view.also, ...(silenced ? view.silenced : [])]
}

/** Problems began together when the first error of each is within this of the first of them all. */
const TOGETHER = HOUR

function togetherOf(cards: readonly Card[], hours: (id: string) => Hours, w: Window): Lanes['together'] {
  const starts = cards
    .filter((c) => c.problem.status !== 'ignored' && hours(c.problem.id).times?.length)
    .map((c) => ({ id: c.problem.id, at: stretchOf(hours(c.problem.id), c.problem).since }))
    .filter((s) => s.at >= w.from && s.at < w.to)
    .sort((a, b) => a.at - b.at)
  let best: typeof starts = []
  // They are in order: the end of the window only moves on with its start.
  for (let i = 0, end = 0; i < starts.length; i++) {
    while (end < starts.length && starts[end].at - starts[i].at <= TOGETHER) end++
    if (end - i > best.length) best = starts.slice(i, end)
  }
  return best.length > 1 ? { ids: best.map((s) => s.id), from: best[0].at, to: best[best.length - 1].at } : null
}

export function lanesOf(o: {
  cards: readonly Card[]
  /** The ones that get a lane; the first ones, when not said. What is told of them all counts every one. */
  drawn?: readonly Card[]
  /** The last day to the moment, and the month by hour. */
  day: Activity | null
  month: Activity | null
  range: Range
  window: Window
  clock: Clock
  now: number
  hueOf: (worker: string) => Hue
  /** From when on no error means that there was none. */
  known: number
  brief?: boolean
}): Lanes {
  const { window: w, clock, now } = o
  const lately = (id: string) => hoursOf(o.day, id)
  const hours = (id: string) => (o.range === 2 ? hoursOf(o.month, id) : lately(id))
  const cards = [...o.cards]
  const many = Math.ceil((w.to - w.from) / w.step)
  const counts = cards.map((c) => spread(hours(c.problem.id), w.from, w.step, many))
  const tracks = (o.drawn ?? cards.slice(0, LANES)).map((c): TimelineTrack => {
    const p = c.problem
    const n = between(hours(p.id), w.from, w.to)
    const silent = p.status === 'ignored'
    const state = silent
      ? p.rule
        ? ruleSaid(p.rule, p.worker)
        : 'Silenced'
      : `${p.worker}${c.going ? ' · still going' : c.back ? ' · came back' : ''}`
    const marks = marksOf(hours(p.id), w, now)
    return {
      id: p.id,
      label: p.title,
      // On a phone the name takes the line: the number, and that it goes on.
      detail: o.brief
        ? `${c.today || n}${c.going ? ', still going' : ''}`
        : `${state} · ${n ? count(n, 'error') : w.from >= knownFrom(c.watch, o.range === 2 ? o.month : o.day) ? 'none here' : 'none known here'}`,
      // Over a week its marks are thin: the words say which asks for attention.
      detailTone: o.range === 2 && !silent ? (c.going ? 'danger' : c.back ? 'warning' : undefined) : undefined,
      // Red is for one that goes on.
      hue: c.going ? 'rose' : o.hueOf(p.worker),
      muted: silent,
      marks: c.going ? marks.map((m) => ({ ...m, state: 'failed' as const })) : marks,
      note: marks.length ? undefined : noteOf(p.last, clock, now),
    }
  })
  const together = togetherOf(cards, lately, w)
  const heard = cards.flatMap((card, i) => (card.problem.status === 'ignored' ? [] : [{ card, counts: counts[i] }]))
  const bars = Array.from({ length: many }, (_, i) => {
    const from = w.from + i * w.step
    const inIt = heard
      .filter((r) => r.counts[i] > 0)
      .map((r) => ({ card: r.card, n: r.counts[i] }))
      .sort((a, b) => b.n - a.n)
    const tone: Tone = inIt.some((r) => r.card.going) ? 'danger' : inIt.some((r) => r.card.back) ? 'warning' : 'faint'
    return {
      from,
      to: from + w.step,
      n: inIt.reduce((n, r) => n + r.n, 0),
      known: from >= o.known,
      ahead: from > now,
      tone,
      in: inIt,
    }
  })
  return {
    window: w,
    cards,
    tracks,
    highlights: together
      ? [
          {
            at: together.from,
            for: together.to - together.from,
            tone: 'warning',
            label: `${words(together.ids.length)} problems began`,
          },
        ]
      : [],
    together,
    bars,
  }
}

/** `10:45 to 11:31, three problems began`. */
export const togetherText = (t: NonNullable<Lanes['together']>, clock: Clock): string => {
  const [a, b] = [t.from, t.to].map((at) => clockTime(clock, at).slice(0, 5))
  return `${a === b ? `At ${a}` : `${a} to ${b}`}, ${words(t.ids.length)} problems began`
}

/** What the lanes say, in one or two sentences. */
export function lanesHero(
  lanes: Lanes,
  /** The words for when the lanes have nothing of their own to say. */
  usual: string,
  month: Activity | null,
  clock: Clock,
  now: number,
  range: Range,
): string {
  const open = lanes.cards.filter((c) => c.problem.status !== 'ignored')
  if (range === 2) {
    const daily = open.filter((c) => dailyOf(hoursOf(month, c.problem.id), clock, now))
    const news = open.filter((c) => !daily.includes(c) && c.today > 0)
    if (daily.length && daily.length + news.length === open.length) {
      const [one] = daily
      const night = /night/.test(dailyOf(hoursOf(month, one.problem.id), clock, now) ?? '')
      const often = night ? 'every night' : 'every day'
      const said = daily.length === 1 ? `One comes ${often}.` : `${upper(words(daily.length))} come every day.`
      return news.length ? `${said} The ${news.length === 1 ? 'other' : 'others'} came today.` : said
    }
    return usual
  }
  const { together } = lanes
  const going = open.filter((c) => c.going)
  if (together) {
    const began = `${upper(words(together.ids.length))} began together`
    const others = going.filter((c) => !together.ids.includes(c.problem.id))
    if (others.length)
      return `${began}. ${others.length === 1 ? 'Another one is' : `${upper(words(others.length))} others are`} still going.`
    return going.length
      ? `${began}, and ${going.length === together.ids.length ? '' : 'some '}still go on`
      : `${began}${open.every((c) => c.stopped || !together.ids.includes(c.problem.id)) ? ', and stopped by themselves' : ''}`
  }
  if (going.length) return going.length === 1 ? 'One is still going' : `${upper(words(going.length))} are still going`
  return usual
}

/** `warehouse-api sent no reply 27, and 11 more in 2 problems`. */
export function barText(bar: Lanes['bars'][number]): string {
  const [first, ...rest] = bar.in
  if (!first) return bar.ahead ? 'Still to come' : bar.known ? 'No errors' : 'None known'
  const more = rest.reduce((n, r) => n + r.n, 0)
  return `${first.card.problem.title} ${first.n}${rest.length ? `, and ${more} more in ${count(rest.length, 'problem')}` : ''}`
}

/** `11:30 to 12:00`, `Mon 06:00 to 12:00`. */
export function barTime(bar: Lanes['bars'][number], range: Range, clock: Clock): string {
  const hm = (at: number) => clockTime(clock, at).slice(0, 5)
  return `${range === 2 ? `${WEEKDAYS[parts(clock, bar.from).weekday]} ` : ''}${hm(bar.from)} to ${hm(bar.to)}`
}

/** What else happened around the start of one, by how far from it: `20 min after`. */
export function around(card: Card, cards: readonly Card[], many = 3): { card: Card; say: string }[] {
  const at = card.stretch.since
  return cards
    .filter((c) => c !== card && c.problem.status !== 'ignored')
    .map((c) => ({ card: c, gap: c.stretch.since - at }))
    .filter((r) => Math.abs(r.gap) < DAY)
    .sort((a, b) => Math.abs(a.gap) - Math.abs(b.gap))
    .slice(0, many)
    .sort((a, b) => a.gap - b.gap)
    .map(({ card: c, gap }) => {
      const m = Math.round(Math.abs(gap) / MINUTE)
      const said = m < 60 ? `${m} min` : `${Math.floor(m / 60)} h${m % 60 ? ` ${m % 60} min` : ''}`
      return { card: c, say: m ? `${said} ${gap > 0 ? 'after' : 'before'}` : 'at the same time' }
    })
}
