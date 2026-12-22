/** Finding a memory by its words, and what it is made of. */

import type { TreemapItem } from '@iii-dev/native-ui'
import type { Memory } from './api'
import { holds, type Span, spans } from './match'
import type { Place } from './places'
import { count } from './time'
import { type Moment, subject } from './words'

const PLAIN = /^[\x20-\x7e]*$/

/** Without case nor accents: "sao" finds "São". */
export function folded(text: string): string {
  const small = text.toLowerCase()
  if (PLAIN.test(small)) return small
  try {
    return small.normalize('NFD').replace(/\p{M}/gu, '')
  } catch {
    // An engine without the tables: accents count.
    return small
  }
}

const WORD = /[\p{L}\p{N}]+/gu

type Read = Pick<Memory, 'key' | 'text' | 'about'>
/** Of each memory, the letters of its words and of what it is about, folded: they are read once. */
const letters = new Map<string, { of: Read; low: string }>()

const known = (m: Read): string | undefined => {
  const had = letters.get(m.key)
  if (!had) return undefined
  if (had.of !== m && (had.of.text !== m.text || had.of.about.join(' ') !== m.about.join(' '))) return undefined
  return had.low
}
const lettersOf = (m: Read): string => {
  const had = known(m)
  if (had !== undefined) return had
  const low = folded(`${m.text} ${m.about.join(' ')}`)
  letters.set(m.key, { of: m, low })
  return low
}

/** Letters gone through in one go: some milliseconds. */
const STEP = 150_000
/** What one memory costs, in letters: to read them, more when they may have accents; and to look for words in them. */
const ACCENTED = 8
const LOOK = 100
const LOOKED = 0.1
/** Memories that left are kept until there are this many more than there are to read. */
const LEFT = 1000

/**
 * The ones that have the words of `query`, in the order given. It stops every
 * `STEP`, with what it found so far: there can be thousands, and long ones.
 */
export function* searching<T extends Read>(query: string, all: readonly T[]): Generator<readonly T[], readonly T[]> {
  if (letters.size > 2 * all.length + LEFT) letters.clear()
  const is = finder(query)
  const found: T[] = []
  let spent = 0
  for (const m of all) {
    spent += LOOK + m.text.length * LOOKED
    if (known(m) === undefined) spent += m.text.length * (PLAIN.test(m.text) ? 1 : ACCENTED)
    if (is(m)) found.push(m)
    if (spent > STEP) {
      yield found
      spent = 0
    }
  }
  return found
}

/** Whether every word of `query` begins a word of a memory, or the whole of it is in it. */
export function finder(query: string): (m: Read) => boolean {
  const q = folded(query.trim())
  if (!q) return () => true
  const words = q.match(WORD) ?? []
  return (m) => {
    const low = lettersOf(m)
    return low.includes(q) || (words.length > 0 && words.every((w) => holds(low, w, true)))
  }
}

/** Where the words of `query` are in a text, to show in what was found. */
export function hits(query: string): (text: string) => Span[] {
  const words = folded(query).match(WORD) ?? []
  return (text) => {
    // Letters of two pieces fold to one, and the places move: then their accents count.
    const plain = folded(text)
    const low = plain.length === text.length ? plain : text.toLowerCase()
    return words.flatMap((w) => spans(low, w, true))
  }
}

export type View = 'all' | 'note' | 'once' | 'ending' | 'gone'
export const VIEWS: readonly { view: View; text: string }[] = [
  { view: 'all', text: 'All' },
  { view: 'note', text: 'Agents’ notes' },
  { view: 'once', text: 'Said once' },
  { view: 'ending', text: 'Running out' },
  { view: 'gone', text: 'Forgotten' },
]

export function inView(m: Memory, view: View, at: Moment): boolean {
  if (view === 'note') return m.note
  if (view === 'once') return m.said === 1 && !m.note
  if (view === 'ending') return m.until !== null && m.until > at.now
  return view === 'all'
}

const REST = '…'
/** Subjects of one memory are one tile, past this many. */
const TILES = 12
/** The share of the map under which a tile is narrow. */
const NARROW = 0.2

/** How many of these there are of each bank. */
export function perBank(all: readonly Memory[]): ReadonlyMap<string, number> {
  const n = new Map<string, number>()
  for (const m of all) n.set(m.bank, (n.get(m.bank) ?? 0) + 1)
  return n
}

/** The tiles of what `memories` are about: by place, or by subject inside one. */
export function tiles(memories: readonly Memory[], places: readonly Place[], inside: Place | null): TreemapItem[] {
  if (!inside) {
    const per = perBank(memories)
    return places.flatMap((p) => {
      const n = per.get(p.bank)
      if (!n) return []
      // A small tile has room for a word and a number.
      const narrow = n < memories.length * NARROW
      const label = narrow ? p.name.slice(p.name.lastIndexOf('/') + 1) : p.name
      return [{ id: p.bank, label, detail: narrow ? String(n) : count(n, 'memory', 'memories'), value: n, hue: p.hue }]
    })
  }
  const by = new Map<string, number>()
  for (const m of memories) {
    if (m.bank !== inside.bank) continue
    const about = subject(m) ?? REST
    by.set(about, (by.get(about) ?? 0) + 1)
  }
  const all = [...by].sort((a, b) => b[1] - a[1])
  const small = all.slice(TILES - 1)
  const kept = small.length > 1 ? all.slice(0, TILES - 1) : all
  const tile = (id: string, label: string, n: number) => ({ id, label, detail: String(n), value: n, hue: inside.hue })
  return [
    ...kept.map(([about, n]) => tile(about, about === REST ? 'No subject' : about, n)),
    ...(small.length > 1
      ? [
          tile(
            REST + REST,
            'The rest',
            small.reduce((n, [, x]) => n + x, 0),
          ),
        ]
      : []),
  ]
}

/** Whether a memory is in the tile picked inside a place. */
export function inTile(m: Memory, tile: string, all: readonly TreemapItem[]): boolean {
  const about = subject(m) ?? REST
  return tile === REST + REST ? !all.some((t) => t.id === about) : about === tile
}

/** Subjects of fewer than this share the tile of their place. */
const FEW = 3

/** What all of it is about, in one map: the id is the JSON of [bank, subject or null]. */
export function pieces(memories: readonly Memory[], places: readonly Place[]): TreemapItem[] {
  const all = new Map(places.map((p) => [p.bank, new Map<string | null, number>()]))
  for (const m of memories) {
    const by = all.get(m.bank)
    const about = subject(m)
    by?.set(about, (by.get(about) ?? 0) + 1)
  }
  return places.flatMap((p) => {
    const by = [...(all.get(p.bank) ?? [])]
    const large = by.filter(([about, n]) => about !== null && n >= FEW)
    const rest = by.reduce((n, [, x]) => n + x, 0) - large.reduce((n, [, x]) => n + x, 0)
    const tile = (about: string | null, n: number) => ({
      id: JSON.stringify([p.bank, about]),
      label: about ?? (large.length ? 'The rest' : p.name),
      detail: String(n),
      value: n,
      hue: p.hue,
    })
    return [...large.map(([about, n]) => tile(about, n)), ...(rest ? [tile(null, rest)] : [])]
  })
}
