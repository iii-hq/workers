/**
 * A colour per worker, the same on every screen, in every widget and after a
 * restart, and never another because a worker came or went. Red is not among
 * them: it says that something is going on now.
 */

import type { Hue } from '@iii-dev/native-ui'

export const HUES: readonly Hue[] = ['purple', 'teal', 'blue', 'green', 'amber']

/** The colour each worker had: what keeps it when others come and go. */
export type Kept = Readonly<Record<string, Hue>>

/** FNV-1a, 32 bits. */
function hash(text: string): number {
  let h = 0x811c9dc5
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 0x01000193)
  return h >>> 0
}

/** What a stored record of colours says, without what is not one. */
export function readKept(v: unknown): Kept {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return {}
  return Object.fromEntries(Object.entries(v).filter((entry): entry is [string, Hue] => HUES.includes(entry[1] as Hue)))
}

/** Workers past this many are forgotten, the ones not on screen first. */
const MOST = 200

/**
 * The colours of these workers. One that had a colour keeps it; a new one
 * takes the colour its name points to when fewer have no other, so five
 * workers have five colours.
 */
export function huesOf(workers: readonly string[], kept: Kept = {}): Kept {
  const all = [...new Set(workers)]
  const known = Object.entries(kept).filter(([w]) => !all.includes(w))
  const keep: Record<string, Hue> = Object.fromEntries(known.slice(-Math.max(0, MOST - all.length)))
  const used = new Array<number>(HUES.length).fill(0)
  const fresh: string[] = []
  for (const w of all) {
    const had = kept[w]
    if (had === undefined) {
      fresh.push(w)
      continue
    }
    keep[w] = had
    used[HUES.indexOf(had)]++
  }
  // In an order of their own, so that the same workers seen for the first time look the same on every device.
  for (const w of fresh.sort((a, b) => hash(a) - hash(b) || (a < b ? -1 : 1))) {
    const h = hash(w)
    let best = h % HUES.length
    for (let i = 1; i < HUES.length; i++) {
      const at = (h + i) % HUES.length
      if (used[at] < used[best]) best = at
    }
    used[best]++
    keep[w] = HUES[best]
  }
  return keep
}
