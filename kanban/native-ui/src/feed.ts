/**
 * Rows for a List without redoing it on every change: a row is cached by its
 * ticket (rows.ts), so a write that touches one ticket sends one row, and one
 * that puts it elsewhere takes it from its place to the other. What is a lot
 * at once (the whole board read, another order, every ticket chosen) goes in
 * steps, each a VM turn of its own, so no step comes near the VM's deadline.
 */

import { type createList, getOwner, iii, onCleanup, untrack } from '@iii-dev/native-ui'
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
/**
 * `FIRST` divided between Lists of so many rows: a short one leaves its room to the longer ones, and the one on screen,
 * where only one is (`seen`), takes what it needs before the others.
 */
export function firstOf(sizes: readonly number[], seen = -1, room = FIRST): number[] {
  if (seen in sizes) {
    const its = Math.min(sizes[seen], room)
    const rest = firstOf(
      sizes.map((size, i) => (i === seen ? 0 : size)),
      -1,
      room - its,
    )
    rest[seen] = its
    return rest
  }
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
 * of them at once, is a part of `FIRST` where there are several Lists. A row that can't be made is left out, and said:
 * the others come. It stops with the page that made it.
 */
export function createFeeder(): (
  source: Source,
  keys: readonly string[],
  rowAt: (i: number) => TicketRow,
  first?: number,
) => void {
  /** What each source still misses: makes at most so many rows, and says how many it made and if it has them all. */
  const waiting = new Map<Source, (most: number) => [made: number, all: boolean]>()
  /** The next step, on its way. */
  let next: ReturnType<typeof setTimeout> | undefined

  const turn = () => {
    next = undefined
    let room = CHUNK
    for (const [source, go] of waiting) {
      try {
        const [made, all] = go(room)
        if (all) waiting.delete(source)
        room -= made
      } catch (err) {
        // One List doesn't stop the others.
        waiting.delete(source)
        iii.reportError(err)
      }
      if (room <= 0) break
    }
    later()
  }
  const later = () => {
    if (waiting.size && next === undefined) next = setTimeout(turn, FEED_PAUSE)
  }
  if (getOwner())
    onCleanup(() => {
      waiting.clear()
      clearTimeout(next)
    })

  return function feed(source, all, rowAt, first = FIRST) {
    waiting.delete(source)
    const items = () => untrack(() => source.items())
    /** The keys that have a row, and which row of the caller's each is once one was left out. */
    let keys = all
    let places: number[] | null = null
    let said = false
    /** The row of `keys[i]`, or null when it can't be made: then it isn't in `keys` any more. */
    const make = (i: number): TicketRow | null => {
      try {
        return rowAt(places ? places[i] : i)
      } catch (err) {
        if (!said) iii.reportError(err)
        said = true
        places ??= all.map((_, at) => at)
        places.splice(i, 1)
        keys = keys.filter((_, at) => at !== i)
        return null
      }
    }

    /** The rows it has are the first ones of `keys`, each in its place; false: one of them can't be made. */
    const place = (ops: readonly [at: number, out: boolean][]): boolean => {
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
        const row = out ? null : make(to)
        if (row) come.push(row)
        else if (out) gone += 1
        else return false
      }
      tell()
      return true
    }

    // First the places.
    let ops: ReturnType<typeof moves>
    do {
      ops = moves(
        items().map((row) => row.key),
        keys,
      )
    } while (ops && !place(ops))
    if (!ops) {
      const now = items()
      let same = 0
      while (now[same]?.key === keys[same]) same += 1
      const rows: TicketRow[] = []
      // One that can't be made is work too: the turns after this one go on.
      for (let tries = 0; same + rows.length < keys.length && tries < first; tries++) {
        const row = make(same + rows.length)
        if (row) rows.push(row)
      }
      source.splice(same, now.length - same, ...rows)
    }

    // Then what each says, and the ones still missing.
    let i = 0
    const go = (most: number): [made: number, all: boolean] => {
      let shown = items()
      const end = i + LOOKS
      let made = 0
      while (i < Math.min(end, keys.length) && made < most) {
        const at = i
        const run: TicketRow[] = []
        while (i < Math.min(end, keys.length) && made < most) {
          const key = keys[i]
          const row = make(i)
          if (!row) {
            made += 1
            // What it said before goes as well.
            if (shown[i]?.key === key) {
              source.splice(i, 1)
              shown = items()
            }
            continue
          }
          if (row === shown[i]) {
            if (!run.length) i += 1
            break
          }
          run.push(row)
          made += 1
          i += 1
        }
        if (run.length) source.splice(at, Math.min(run.length, Math.max(0, shown.length - at)), ...run)
      }
      return [made, i >= keys.length]
    }
    if (go(ops ? first : 0)[1]) return
    waiting.set(source, go)
    later()
  }
}
