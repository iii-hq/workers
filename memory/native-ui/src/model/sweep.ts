/** All of it as a table: what each side row shows, and in which order. */

import type { Memory } from './api'
import type { Place } from './places'
import { DAY, midnight } from './time'
import { day, ends, type Moment } from './words'

/** What to show: `all`, a bank, or one of the kinds worth a look. */
export type Look = 'new' | 'note' | 'once' | 'ending' | 'gone'
export const LOOKS: readonly { id: Look; text: string }[] = [
  { id: 'new', text: 'New in 7 days' },
  { id: 'note', text: 'Agents’ notes' },
  { id: 'once', text: 'Said once, long ago' },
  { id: 'ending', text: 'Running out' },
  { id: 'gone', text: 'Forgotten' },
]
/** Days without a word of it: long ago. */
const LONG = 14

/** What `show` takes. `learnt` is when it was, 0 when that was before the days read. */
export function fitting(show: string, at: Moment): (m: Memory, learnt: number) => boolean {
  if (show === 'all') return () => true
  if (show === 'new') {
    const week = midnight(at.clock, at.now, -6)
    return (_, learnt) => learnt >= week
  }
  if (show === 'note') return (m) => m.note
  if (show === 'once') return (m) => m.said === 1 && !m.note && at.now - m.last > LONG * DAY
  if (show === 'ending') return (m) => m.until !== null && m.until > at.now
  return (m) => m.bank === show
}

/** How many `fitting` takes of each kind, of all of them in one go. */
export function tallied(all: readonly Memory[], at: Moment, learntOn: ReadonlyMap<string, number>) {
  const [week, long] = [midnight(at.clock, at.now, -6), at.now - LONG * DAY]
  const n: Record<Exclude<Look, 'gone'>, number> = { new: 0, note: 0, once: 0, ending: 0 }
  for (const m of all) {
    if (m.note) n.note++
    else if (m.said === 1 && m.last < long) n.once++
    if (m.until !== null && m.until > at.now) n.ending++
    if ((learntOn.get(m.key) ?? 0) >= week) n.new++
  }
  return n
}

/** How many times said the bar tells apart: that many and more are one part. */
export const OFTEN = 6

export interface Sums {
  /** How many of each bank. */
  per: ReadonlyMap<string, number>
  /** How many said once, twice, up to `OFTEN` and more. */
  said: readonly number[]
  ending: number
  /** Learnt today, and last said, or gone, today. */
  learnt: number
  last: number
}

/** What the table says over its columns, of all of them in one go. */
export function summed(all: readonly Memory[], at: Moment, learntOn: ReadonlyMap<string, number>): Sums {
  const today = midnight(at.clock, at.now)
  const per = new Map<string, number>()
  const said = Array.from({ length: OFTEN }, () => 0)
  let [ending, learnt, last] = [0, 0, 0]
  for (const m of all) {
    per.set(m.bank, (per.get(m.bank) ?? 0) + 1)
    said[Math.min(m.said, OFTEN) - 1]++
    if (m.until !== null && m.until > at.now) ending++
    if ((learntOn.get(m.key) ?? 0) >= today) learnt++
    if ((m.gone ?? m.last) >= today) last++
  }
  return { per, said, ending, learnt, last }
}

export interface Sort {
  id: string
  dir: 'asc' | 'desc'
}

/** The order they are given in: the last said first. */
export const given = ({ id, dir }: Sort): boolean => id === 'last' && dir === 'desc'

/** The order after a tap on a column's title: again turns it. */
export const turned = (now: Sort, id: string): Sort =>
  now.id === id
    ? { id, dir: now.dir === 'desc' ? 'asc' : 'desc' }
    : { id, dir: id === 'where' || id === 'told' ? 'asc' : 'desc' }

const FOREVER = Number.MAX_SAFE_INTEGER

/** Of ones in the order `given`; the ones that are the same there stay in it. */
export function sorted(memories: readonly Memory[], places: readonly Place[], sort: Sort): readonly Memory[] {
  if (given(sort)) return memories
  const { id, dir } = sort
  const rank = new Map(places.map((p, i) => [p.bank, i]))
  const by = (m: Memory): number => {
    if (id === 'where') return rank.get(m.bank) ?? places.length
    if (id === 'said') return m.said
    // The ones of every chat, the ones that end, the soonest first, then the rest.
    if (id === 'told') return m.pinned ? 0 : (m.until ?? FOREVER)
    return m.gone ?? m.last
  }
  const turn = dir === 'desc' ? -1 : 1
  return memories
    .map((m) => ({ m, at: by(m) * turn }))
    .sort((a, b) => a.at - b.at)
    .map(({ m }) => m)
}

export interface SweepRow {
  key: string
  text: string
  where: string
  said: number | null
  last: string
  told: string
  /** It is told until a day, and that is still to come. */
  ends: boolean
  /** The person began other words for it, and they are not saved. */
  unsaved: boolean
}

/** Letters of a cell: the pane beside the table has all of them. */
const CELL = 240

export function rowOf(m: Memory, at: Moment, time: (at: number) => string, unsaved: boolean): SweepRow {
  const text = m.text.length > CELL ? `${m.text.slice(0, CELL - 1)}…` : m.text
  if (m.gone !== null) {
    return {
      key: m.key,
      text,
      where: m.bank,
      said: null,
      last: day(at, m.gone),
      told: m.into ? 'replaced' : 'forgotten',
      ends: false,
      unsaved,
    }
  }
  const last = day(at, m.last)
  const until = m.pinned ? null : ends(m.until, at)
  return {
    key: m.key,
    text,
    where: m.bank,
    said: m.said,
    last: last === 'today' ? time(m.last) : last,
    told: m.pinned ? 'every chat' : (until ?? 'if it comes up'),
    ends: until !== null && m.until !== null && m.until > at.now,
    unsaved,
  }
}
