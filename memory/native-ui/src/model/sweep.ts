/** All of it as a table: what each side row shows, and in which order. */

import type { Memory } from './api'
import type { Place } from './places'
import { DAY, daysAway } from './time'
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

/** `learnt` is when it was, 0 when that was before the days read. */
export function fits(m: Memory, show: string, at: Moment, learnt: number): boolean {
  if (show === 'all') return true
  if (show === 'new') return learnt > 0 && daysAway(at.clock, learnt, at.now) > -7
  if (show === 'note') return m.note
  if (show === 'once') return m.said === 1 && !m.agent && at.now - m.last > LONG * DAY
  if (show === 'ending') return m.until !== null && m.until > at.now
  return m.bank === show
}

export interface Sort {
  id: string
  dir: 'asc' | 'desc'
}

/** The order after a tap on a column's title: again turns it. */
export const turned = (now: Sort, id: string): Sort =>
  now.id === id
    ? { id, dir: now.dir === 'desc' ? 'asc' : 'desc' }
    : { id, dir: id === 'where' || id === 'told' ? 'asc' : 'desc' }

const FOREVER = Number.MAX_SAFE_INTEGER

export function sorted(memories: readonly Memory[], places: readonly Place[], { id, dir }: Sort): Memory[] {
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
    .sort((a, b) => a.at - b.at || b.m.last - a.m.last || (a.m.key < b.m.key ? -1 : 1))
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
}

/** Letters of a cell: the pane beside the table has all of them. */
const CELL = 240

export function rowOf(m: Memory, at: Moment, time: (at: number) => string): SweepRow {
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
  }
}
