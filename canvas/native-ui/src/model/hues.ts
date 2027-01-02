/** A colour for each project, the same one for as long as this device remembers it. */

import type { Hue } from '@iii-dev/native-ui'

/** In the order they are given: no two neighbours look alike. */
const HUES: readonly Hue[] = ['green', 'purple', 'amber', 'blue', 'teal', 'rose']

export type Kept = ReadonlyMap<string, Hue>

export function readKept(stored: unknown): Kept {
  if (!stored || typeof stored !== 'object' || Array.isArray(stored)) return new Map()
  return new Map(Object.entries(stored).filter((e): e is [string, Hue] => HUES.includes(e[1] as Hue)))
}

/** What was kept, with a colour for each name that has none yet: the one the fewest of them have. */
export function withHues(names: readonly string[], kept: Kept): Kept {
  const all = new Map(kept)
  for (const name of names) {
    if (all.has(name)) continue
    const uses = HUES.map((hue) => names.filter((n) => all.get(n) === hue).length)
    all.set(name, HUES[uses.indexOf(Math.min(...uses))])
  }
  return all
}
