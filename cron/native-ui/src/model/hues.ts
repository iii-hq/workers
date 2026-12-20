/**
 * A color per schedule, the same on every screen, in every widget and after
 * a restart. It is worked out from what the schedules are (who owns them,
 * their name, their expression), not from ids: one in code gets a new id
 * each time its worker comes back.
 */

import type { Hue } from '@iii-dev/native-ui'
import type { Schedule } from './api'
import { isDense, nameOf } from './words'

const HUES: readonly Hue[] = ['blue', 'green', 'teal', 'purple', 'amber', 'rose']

export const keyOf = (s: Schedule): string =>
  s.origin === 'saved' ? s.id : [s.origin, s.owner.name ?? '', nameOf(s), s.expression].join('|')

/** FNV-1a, 32 bits. */
function hash(text: string): number {
  let h = 0x811c9dc5
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 0x01000193)
  return h >>> 0
}

/**
 * Each schedule by id. One takes the color its key points to, or the next
 * that fewer others have, so six schedules have six colors. The ones that
 * fire every few seconds stay in the ink: they are the ground, not an event.
 */
export function huesOf(schedules: readonly Schedule[]): ReadonlyMap<string, Hue> {
  const out = new Map<string, Hue>()
  const used = new Array<number>(HUES.length).fill(0)
  const keyed = schedules.map((s) => ({ s, h: hash(keyOf(s)) })).sort((a, b) => a.h - b.h || (a.s.id < b.s.id ? -1 : 1))
  for (const { s, h } of keyed) {
    if (isDense(s)) {
      out.set(s.id, 'none')
      continue
    }
    let best = h % HUES.length
    for (let i = 1; i < HUES.length; i++) {
      const at = (h + i) % HUES.length
      if (used[at] < used[best]) best = at
    }
    used[best]++
    out.set(s.id, HUES[best])
  }
  return out
}
