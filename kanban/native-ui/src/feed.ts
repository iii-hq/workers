/**
 * Rows for a List without redoing it on every change: a row is cached by its
 * ticket (rows.ts), so a write that touches one ticket sends one row, and one
 * that puts it elsewhere takes it from its place to the other. What is a lot
 * at once (the whole board read, another order, every ticket chosen) goes in
 * steps, each a VM turn of its own, so no step comes near the VM's deadline.
 */

import { type createList, untrack } from '@iii-dev/native-ui'
import type { TicketRow } from './rows'

type Source = ReturnType<typeof createList<TicketRow>>

/**
 * The most rows that are made at once, for all the Lists of a feeder together: in the first step, which makes the page
 * too and is more than any screen shows, and in each after it.
 */
export const FIRST = 50
export const CHUNK = 80
/** The pause between steps (ms): each step is a turn of its own, and a touch can come in between. */
export const FEED_PAUSE = 1
/** `FIRST` divided between Lists of so many rows: a short one leaves its room to the longer ones. */
export function firstOf(sizes: readonly number[], room = FIRST): number[] {
  const shares = sizes.map(() => 0)
  const order = sizes.map((size, i) => ({ size, i })).sort((a, b) => a.size - b.size)
  order.forEach(({ size, i }, n) => {
    shares[i] = Math.min(size, Math.floor(room / (sizes.length - n)))
    room -= shares[i]
  })
  return shares
}

/** Past this many tickets that came, went or changed place, the list is said again from the first of them. */
const MOST_MOVES = 60
/** Rows between two changes of a List that are said again with them: each change by itself costs about as much. */
const NEAR = 8
/** The most rows a step looks at to find the ones that say something else now. */
const LOOKS = 1000

/**
 * What takes `now` to the keys of `next`, one row at a time: `[at, true]` takes out the row there, `[at, false]` puts
 * in the one `next` has there. A row is never there twice, not even between two of them. What `next` has past the last
 * row of `now` is left out. Null when it is not a few.
 */
export function moves(now: readonly string[], next: readonly string[]): [at: number, out: boolean][] | null {
  const ops: [number, boolean][] = []
  let places: Map<string, number> | undefined
  let wanted: Set<string> | undefined
  /** Taken out of further down, and put in where `next` has them. */
  const taken = new Set<string>()
  let i = 0
  let j = 0
  while (i < now.length) {
    const has = now[i]
    if (taken.has(has)) i += 1
    else if (has === next[j]) {
      i += 1
      j += 1
    } else {
      wanted ??= new Set(next)
      // It went, or it goes further down: the next one is already in its place.
      if (j >= next.length || !wanted.has(has) || now[i + 1] === next[j]) {
        ops.push([j, true])
        i += 1
      } else {
        places ??= new Map(now.map((key, at) => [key, at]))
        const old = places.get(next[j]) ?? -1
        if (old > i) {
          let at = j
          for (let k = i; k < old; k++) if (!taken.has(now[k])) at += 1
          ops.push([at, true])
          taken.add(next[j])
        }
        ops.push([j, false])
        j += 1
      }
    }
    if (ops.length > MOST_MOVES) return null
  }
  return ops
}

/**
 * `feed(source, keys, rowAt, first)`: the source gets a row per key, each made when its step comes; `first`, how many
 * of them at once, is a part of `FIRST` where there are several Lists.
 */
export function createFeeder(): (
  source: Source,
  keys: readonly string[],
  rowAt: (i: number) => TicketRow,
  first?: number,
) => void {
  /** What each source still misses: makes at most so many rows, and says how many it made and if it has them all. */
  const waiting = new Map<Source, (most: number) => [made: number, all: boolean]>()
  /** The next step is on its way. */
  let turning = false

  const turn = () => {
    let room = CHUNK
    for (const [source, go] of waiting) {
      const [made, all] = go(room)
      if (all) waiting.delete(source)
      room -= made
      if (room <= 0) break
    }
    turning = waiting.size > 0
    if (turning) setTimeout(turn, FEED_PAUSE)
  }

  return (source, keys, rowAt, first = FIRST) => {
    waiting.delete(source)
    const items = () => untrack(() => source.items())

    // First the places: then the rows it has are the first ones of `keys`.
    const now = items().map((row) => row.key)
    const ops = moves(now, keys)
    if (ops) {
      // One splice for what goes and what comes at one place, or near it.
      let at = 0
      let gone = 0
      let come: TicketRow[] = []
      const tell = () => (gone || come.length) && source.splice(at, gone, ...come)
      for (const [to, out] of ops) {
        const between = to - at - come.length
        if ((gone || come.length) && between >= 0 && between <= NEAR) {
          come.push(...items().slice(at + gone, at + gone + between))
          gone += between
        } else {
          tell()
          at = to
          gone = 0
          come = []
        }
        if (out) gone += 1
        else come.push(rowAt(to))
      }
      tell()
    } else {
      let same = 0
      while (now[same] === keys[same]) same += 1
      const rows: TicketRow[] = []
      for (let i = same; i < keys.length && rows.length < first; i++) rows.push(rowAt(i))
      source.splice(same, now.length - same, ...rows)
    }

    // Then what each says, and the ones still missing.
    let i = 0
    const go = (most: number): [made: number, all: boolean] => {
      const shown = items()
      const end = Math.min(keys.length, i + LOOKS)
      let made = 0
      while (i < end && made < most) {
        const at = i
        const run: TicketRow[] = []
        while (i < end && made < most) {
          const row = rowAt(i)
          if (row === shown[i]) break
          run.push(row)
          made += 1
          i += 1
        }
        if (run.length) source.splice(at, Math.min(run.length, Math.max(0, shown.length - at)), ...run)
        else i += 1
      }
      return [made, i >= keys.length]
    }
    if (go(ops ? first : 0)[1]) return
    waiting.set(source, go)
    if (turning) return
    turning = true
    setTimeout(turn, FEED_PAUSE)
  }
}
