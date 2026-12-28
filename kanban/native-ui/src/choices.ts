/**
 * How the person looks at the board, kept on this device: the view, the lane
 * on screen, the columns unfolded, what the list shows and its order, and
 * the two sides of a ticket.
 */

import { createSignal, iii } from '@iii-dev/native-ui'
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
  keep('lane', id)
}

export function setLook(next: Partial<Look>): void {
  setLookSignal({ ...look(), ...next })
  keep('look', look())
}

export function toggleFold(id: string): void {
  setUnfolded((now) => (now.includes(id) ? now.filter((x) => x !== id) : [...now, id]))
  keep('unfolded', unfolded())
}

export function toggleSide(side: keyof Sides): void {
  setSides((now) => ({ ...now, [side]: !now[side] }))
  keep('sides', sides())
}

/** Each choice as it was left; what was kept by an older version, or by something else, is left out. */
export async function restoreChoices(): Promise<void> {
  const read = async (key: string, use: (value: unknown) => void) => {
    try {
      const value: unknown = await iii.storage.get(key)
      if (value !== null) use(value)
    } catch {
      // Not kept: as it starts.
    }
  }
  await Promise.all([
    read('view', (v) => (v === 'board' || v === 'list') && setViewSignal(v)),
    read('lane', (v) => typeof v === 'string' && !lane() && setLaneSignal(v)),
    read('unfolded', (v) => Array.isArray(v) && setUnfolded(v.filter((x): x is string => typeof x === 'string'))),
    read('look', (v) => setLookSignal(coerceLook(v))),
    read('sides', (v) => {
      const kept = (v ?? {}) as Partial<Sides>
      setSides({ list: kept.list !== false, about: kept.about !== false })
    }),
  ])
}
