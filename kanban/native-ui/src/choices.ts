/**
 * How the person looks at the board, kept on this device: the view, the lane
 * on screen and the columns unfolded (each board has its own), what the list
 * shows and its order, and the two sides of a ticket.
 */

import { createSignal, iii } from '@iii-dev/native-ui'
import { kept } from './boards'
import { coerceLook, DEFAULT_LOOK, type Look } from './look'

export type View = 'board' | 'list'

/** The lane of what waits for the person, before the columns on a phone. */
export const FOR_YOU = '@you'

export interface Sides {
  /** What waits, beside a ticket. */
  list: boolean
  /** What a ticket belongs to. */
  about: boolean
}

const [view, setViewSignal] = createSignal<View>('board')
const [lane, setLaneSignal] = createSignal<string | null>(null)
const [unfolded, setUnfolded] = createSignal<readonly string[]>([])
const [look, setLookSignal] = createSignal<Look>(DEFAULT_LOOK)
const [sides, setSides] = createSignal<Sides>({ list: true, about: true })
/** The ticket opened last: its card is marked when the person comes back. */
const [opened, setOpened] = createSignal<string | null>(null)

export { lane, look, opened, setOpened, sides, unfolded, view }

const keep = (key: string, value: unknown) => {
  iii.storage.set(key, value as never).catch(() => {})
}

export function setView(next: View): void {
  if (view() === next) return
  setViewSignal(next)
  keep('view', next)
}

export function setLane(id: string): void {
  if (lane() === id) return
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
    read('view', (v) => (v === 'board' || v === 'list') && setViewSignal(v)),
    read('look', (v) => setLookSignal(coerceLook(v))),
    read('sides', (v) => {
      const kept = (v ?? {}) as Partial<Sides>
      setSides({ list: kept.list !== false, about: kept.about !== false })
    }),
  ])
}
