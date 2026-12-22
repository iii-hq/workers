/** Finding a memory by its words, and what it is made of. */

import type { TreemapItem } from '@iii-dev/native-ui'
import type { Memory } from './api'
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

const PART = /[\p{L}\p{N}]/u
/** Whether a word of `text` begins with `word`. */
function begins(text: string, word: string): boolean {
  for (let i = text.indexOf(word); i >= 0; i = text.indexOf(word, i + 1)) {
    if (i === 0 || !PART.test(text[i - 1])) return true
  }
  return false
}

/** The texts read before, folded: each key typed looks through all of them again. */
let read = new Map<string, string>()
const MANY = 10_000

/** Whether every word of `query` begins a word of a text, or the whole of it is in it. */
export function finder(query: string): (text: string) => boolean {
  const q = folded(query.trim())
  if (!q) return () => true
  const words = q.match(WORD) ?? []
  return (text) => {
    let t = read.get(text)
    if (t === undefined) {
      if (read.size > MANY) read = new Map()
      t = folded(text)
      read.set(text, t)
    }
    return t.includes(q) || (words.length > 0 && words.every((w) => begins(t, w)))
  }
}

/** The words of `query`, to show in what was found. */
export function hits(query: string): (word: string) => boolean {
  const words = folded(query).match(WORD) ?? []
  return (word) => words.some((w) => folded(word).startsWith(w))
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
  if (view === 'once') return m.said === 1 && !m.agent
  if (view === 'ending') return m.until !== null && m.until > at.now
  return view === 'all'
}

const REST = '…'
/** Subjects of one memory are one tile, past this many. */
const TILES = 12
/** The share of the map under which a tile is narrow. */
const NARROW = 0.2

/** The tiles of what `memories` are about: by place, or by subject inside one. */
export function tiles(memories: readonly Memory[], places: readonly Place[], inside: Place | null): TreemapItem[] {
  if (!inside) {
    return places.flatMap((p) => {
      const n = memories.filter((m) => m.bank === p.bank).length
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
  return places.flatMap((p) => {
    const by = new Map<string | null, number>()
    const own = memories.filter((m) => m.bank === p.bank)
    for (const m of own) by.set(subject(m), (by.get(subject(m)) ?? 0) + 1)
    const large = [...by].filter(([about, n]) => about !== null && n >= FEW)
    const rest = own.length - large.reduce((n, [, x]) => n + x, 0)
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
