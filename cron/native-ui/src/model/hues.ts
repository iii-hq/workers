/**
 * A color per schedule, the same on every screen, in every widget and after
 * a restart, and never another because a schedule came or went. It is worked
 * out from what the schedules are (who owns them, their name, their
 * expression), not from ids: one in code gets a new id each time its worker
 * comes back. Red is not among them: it says that something went wrong.
 */

import type { Hue } from '@iii-dev/native-ui'
import type { Schedule } from './api'
import { isDense, nameOf } from './words'

export const HUES: readonly Hue[] = ['blue', 'green', 'teal', 'purple', 'amber']

/** The color each schedule had, by its key: what keeps it when others come and go. */
export type Kept = Readonly<Record<string, Hue>>

export const keyOf = (s: Schedule): string =>
  s.origin === 'saved' ? s.id : [s.origin, s.owner.name ?? '', nameOf(s), s.expression].join('|')

/** FNV-1a, 32 bits. */
function hash(text: string): number {
  let h = 0x811c9dc5
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 0x01000193)
  return h >>> 0
}

/** What a stored record of colors says, without what is not one. */
export function readKept(v: unknown): Kept {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return {}
  return Object.fromEntries(Object.entries(v).filter((entry): entry is [string, Hue] => HUES.includes(entry[1] as Hue)))
}

/**
 * Each schedule by id, and the colors to keep. One that had a color keeps
 * it. One that has none yet takes the color its key points to when no other
 * has it, else one that fewer others have, so five schedules have five
 * colors. The ones that fire every few seconds stay in the ink: they are the
 * ground, not an event.
 */
export function huesOf(
  schedules: readonly Schedule[],
  kept: Kept = {},
): { hues: ReadonlyMap<string, Hue>; kept: Kept } {
  const hues = new Map<string, Hue>()
  const keep: Record<string, Hue> = {}
  const used = new Array<number>(HUES.length).fill(0)
  const coloured = schedules.filter((s) => {
    if (isDense(s)) hues.set(s.id, 'none')
    return !isDense(s)
  })
  const fresh: { s: Schedule; key: string; h: number }[] = []
  for (const s of coloured) {
    const key = keyOf(s)
    const had = kept[key]
    if (had === undefined) {
      fresh.push({ s, key, h: hash(key) })
      continue
    }
    hues.set(s.id, had)
    keep[key] = had
    used[HUES.indexOf(had)]++
  }
  // The older first, so that the colors of a set seen for the first time are the same on every device.
  fresh.sort((a, b) => a.s.since - b.s.since || a.h - b.h || (a.key < b.key ? -1 : 1))
  for (const { s, key, h } of fresh) {
    let best = h % HUES.length
    for (let i = 1; i < HUES.length; i++) {
      const at = (h + i) % HUES.length
      if (used[at] < used[best]) best = at
    }
    used[best]++
    hues.set(s.id, HUES[best])
    keep[key] = HUES[best]
  }
  return { hues, kept: keep }
}
