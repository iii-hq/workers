/**
 * The project a conversation works on, as `kanban::sessions::project` answers it (kanban/src/session_project.rs), and
 * what the widget of the Context says of it. Pure: no `iii`.
 */

import type { Which } from './api'
import { dateOf, dayOf, nearOf } from './days'
import { plural } from './format'
import type { Counts } from './overview'

/** A milestone; without a name, the tickets that are in none. */
export interface Pile extends Counts {
  id?: string
  name?: string
}
export interface OnTicket {
  key: string
  title: string
  stage: 'doing' | 'review' | 'done'
  /** The place of its pile in `parts`. */
  part: number
  since: number
}
export interface SessionProject {
  id: string
  name: string
  board?: Which
  counts: Counts
  due?: string
  lands?: string
  parts: Pile[]
  /** Completed milestones before the first of `parts`. */
  before?: number
  ticket?: OnTicket
}
export interface Known {
  project: SessionProject
  more?: SessionProject[]
  today: string
}

export const EDGE = 16
/** Between two piles. */
export const APART = 14
/** Between two blocks of one (catalog.json: Blocks, stack). */
const GAP = 4
/** The tallest a pile may be, and the widest a block. */
const TALL = 140
const BLOCK = 34
const ACROSS = [3, 4, 5, 6, 8, 10, 12, 16, 20, 24]
/** What the host draws of one pile (limits.maxBlocks). */
const MOST = 64
export const MINUTE = 60_000

/** How many blocks stand side by side in piles `w` wide, the largest of `most` tickets. */
export function across(most: number, w: number): number {
  const fits = (n: number) => {
    const side = (w - GAP * (n - 1)) / n
    return side <= BLOCK && Math.ceil(Math.min(most, MOST) / n) * (side + GAP) - GAP <= TALL
  }
  return ACROSS.find(fits) ?? ACROSS[ACROSS.length - 1]
}

/** Which piles there is room for: around the one it is at, or the first that isn't done. */
export function inView(p: SessionProject, w: number): { from: number; piles: Pile[] } {
  const room = w < 300 ? 3 : 4
  const open = p.parts.findIndex((m) => m.done < m.total)
  const at = p.ticket ? p.ticket.part : open < 0 ? p.parts.length - 1 : open
  const from = Math.max(0, Math.min(at - 1, p.parts.length - room))
  return { from, piles: p.parts.slice(from, from + room) }
}

/** When it ends, as its dates say or as it goes. */
export function endsSaid(p: SessionProject, day: string): string {
  if (p.counts.done === p.counts.total) return 'All done'
  const [at, today] = [dayOf(p.due ?? p.lands), dayOf(day)]
  if (at === null || today === null) return ''
  if (p.due && at < today) return `${plural(today - at, 'day')} late`
  const near = nearOf(at, today)
  const on = at - today > 1 && near !== dateOf(at, today) ? 'on ' : ''
  return `${p.due ? 'Ends' : 'Lands'} ${on}${near}`
}

export const farSaid = (m: Counts): string => {
  if (!m.total) return 'No tickets yet'
  if (m.done === m.total) return 'Done'
  return m.todo === m.total ? `${m.total} to come` : `${m.done} of ${m.total}`
}

/** What the ticket is to the conversation at `at`. */
export const nowSaid = ({ stage, since }: OnTicket, at: number): string => {
  if (stage === 'review') return 'In review'
  if (stage === 'done') return at - since < 10 * MINUTE ? 'Just done' : 'Done'
  return at - since < 2 * MINUTE ? 'Now, just begun' : 'Now'
}

const STATES = ['done', 'review', 'doing', 'todo'] as const
export const blocksOf = (m: Counts) => STATES.flatMap((state) => Array.from({ length: m[state] }, () => ({ state })))

/** The one who works: a head that looks at the ticket, and a body. */
export const FIGURE = [{ state: 'done' }, { state: 'done', face: true }] as const

/** Where a pile of the milestones on screen stands among all of them. */
export function placeSaid(p: SessionProject, from: number, shown: Pile[]): string {
  const named = (piles: Pile[]) => piles.filter((m) => m.id).length
  const before = p.before ?? 0
  const all = before + named(p.parts)
  const n = named(shown)
  return n && n < all ? `Milestones ${before + from + 1} to ${before + from + n} of ${all}` : ''
}
