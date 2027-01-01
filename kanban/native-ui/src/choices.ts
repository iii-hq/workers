/**
 * How the person looks at the board, kept on this device: the view, the lane
 * on screen and the columns unfolded (each board has its own), what the list
 * shows and its order, and the two sides of a ticket.
 */

import { createSignal, iii } from '@iii-dev/native-ui'
import { kept } from './boards'
import { coerceLook, DEFAULT_LOOK, type Look } from './look'
import type { Span } from './timeline'

export type View = 'pulse' | 'timeline' | 'board' | 'list'

export const VIEWS: { id: View; label: string }[] = [
  { id: 'pulse', label: 'Pulse' },
  { id: 'timeline', label: 'Timeline' },
  { id: 'board', label: 'Board' },
  { id: 'list', label: 'List' },
]

export const SPANS: { id: Span; label: string }[] = [
  { id: 'month', label: 'Month' },
  { id: 'quarter', label: 'Quarter' },
]

/** What the board's lanes are. */
export type Group = 'state' | 'milestone' | 'who'
export const GROUPS: { id: Group; label: string }[] = [
  { id: 'state', label: 'State' },
  { id: 'milestone', label: 'Milestone' },
  { id: 'who', label: 'Who' },
]

/** The lane of what waits for the person, before the columns on a phone. */
export const FOR_YOU = '@you'

export interface Sides {
  /** What waits, beside a ticket. */
  list: boolean
  /** What a ticket belongs to. */
  about: boolean
}

const [view, setViewSignal] = createSignal<View>('pulse')
const [span, setSpanSignal] = createSignal<Span>('quarter')
const [lane, setLaneSignal] = createSignal<string | null>(null)
const [group, setGroupSignal] = createSignal<Group>('state')
/** The lanes that start folded and the person opened. */
const [unfolded, setUnfolded] = createSignal<readonly string[]>([])
const [look, setLookSignal] = createSignal<Look>(DEFAULT_LOOK)
const [sides, setSides] = createSignal<Sides>({ list: true, about: true })
/** The ticket opened last: its card is marked when the person comes back. */
const [opened, setOpened] = createSignal<string | null>(null)

export { group, lane, look, opened, setOpened, sides, span, unfolded, view }

const keep = (key: string, value: unknown) => {
  iii.storage.set(key, value as never).catch(() => {})
}

/** The view before the one on screen; null as the app opens. */
let before: View | null = null
export const cameFrom = (): View | null => before

export function setView(next: View): void {
  if (view() === next) return
  before = view()
  setViewSignal(next)
  keep('view', next)
}

/** A view for a moment (what a search found): the one the person chose comes back the next time. */
export const visitView = (next: View): void => {
  if (view() !== next) before = view()
  setViewSignal(next)
}

export function setSpan(next: Span): void {
  setSpanSignal(next)
  keep('span', next)
}

export function setGroup(next: Group): void {
  setGroupSignal(next)
  keep('group', next)
}

/** Goes to a column nobody chose: not kept, so the next time the board opens as the person had it. */
export function showColumn(id: string): void {
  setGroupSignal('state')
  setLaneSignal(id)
}

export function setLane(id: string): void {
  setLaneSignal(id)
  keep(kept('lane'), id)
}

export function setLook(next: Partial<Look>): void {
  setLookSignal({ ...look(), ...next })
  keep('look', look())
}

export function toggleFold(id: string): void {
  setUnfolded((now) => (now.includes(id) ? now.filter((x) => x !== id) : [...now, id]))
  keep(kept('unfolded'), unfolded())
}

export function toggleSide(side: keyof Sides): void {
  setSides((now) => ({ ...now, [side]: !now[side] }))
  keep('sides', sides())
}

async function read(key: string, use: (value: unknown) => void): Promise<void> {
  try {
    const value: unknown = await iii.storage.get(key)
    if (value !== null) use(value)
  } catch {
    // Not kept: as it starts.
  }
}

/** The other board has other columns, and other tickets. */
export function forgetColumns(): void {
  setLaneSignal(null)
  setUnfolded([])
  setOpened(null)
}

/** What was left of the board on screen's columns; an answer about the one before it is dropped. */
export async function restoreColumns(): Promise<void> {
  const own = (name: string, use: (value: unknown) => void) => {
    const key = kept(name)
    return read(key, (value) => key === kept(name) && use(value))
  }
  await Promise.all([
    own('lane', (v) => typeof v === 'string' && !lane() && setLaneSignal(v)),
    own('unfolded', (v) => Array.isArray(v) && setUnfolded(v.filter((x): x is string => typeof x === 'string'))),
  ])
}

/** Each choice as it was left; what was kept by an older version, or by something else, is left out. */
export async function restoreChoices(): Promise<void> {
  await Promise.all([
    restoreColumns(),
    read('view', (v) => VIEWS.some((x) => x.id === v) && setViewSignal(v as View)),
    read('span', (v) => SPANS.some((x) => x.id === v) && setSpanSignal(v as Span)),
    read('group', (v) => GROUPS.some((x) => x.id === v) && setGroupSignal(v as Group)),
    read('look', (v) => setLookSignal(coerceLook(v))),
    read('sides', (v) => {
      const kept = (v ?? {}) as Partial<Sides>
      setSides({ list: kept.list !== false, about: kept.about !== false })
    }),
  ])
}
