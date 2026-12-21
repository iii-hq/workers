/** One scope's keys and values, read a page at a time and kept by what is heard. */

import { createEffect, createMemo, createRoot, createSignal, on, onCleanup, untrack } from '@iii-dev/native-ui'
import { type PageRead, readable, state } from './api'
import type { Doubter } from './doubts'
import { LATE, precedes, type StateEvent } from './feed'
import { byteOrder, isObject, type Json, same, sizeOver } from './json'
import { Neighbours } from './kinds'
import { type Channel, pages } from './live'
import { type Entry, type Shape, shapeOf } from './shape'
import { onItsPage } from './values'

/** The first page decides table or list, and teaches the types. */
const FIRST = 100
const NEXT = 500
/** Kept at most, in keys and in fields: each write goes over them all, in one step of the VM. */
export const MAX_ENTRIES = 2000
const MAX_FIELDS = 24_000
/** A value with more text or more fields than this is not kept in a list; its page reads it on its own. */
const MAX_KEPT = 200_000
const MAX_KEPT_FIELDS = 3000
/** Comings and goings kept while a count is on its way. */
const MAX_MOVES = 1000
/** Places of keys gone kept at most, when more than this came and went in less than `LATE`. */
const MAX_GONE = 4 * MAX_ENTRIES
/** A key is quiet when nothing more is heard of it for this, in ms. */
const QUIET = 1000
/** How many keys there are is not left in doubt for longer than this, in ms, however long keys go. */
const MAX_UNCOUNTED = 30_000

export interface ScopeData {
  readonly scope: string
  /** In the worker's order of keys, the greatest first: of keys that grow, the newest. */
  readonly entries: () => readonly Entry[]
  /** Keys in the scope. */
  readonly total: () => number
  /** The first page came. */
  readonly loaded: () => boolean
  readonly loading: () => boolean
  readonly error: () => string | null
  /** It could not be read again, and what is here is from before. */
  readonly old: () => boolean
  /** Every key is in `entries`. */
  readonly complete: () => boolean
  /** It read as many as it keeps, and there are more. */
  readonly full: () => boolean
  readonly neighbours: () => Neighbours
  readonly shape: () => Shape
  /** Table or list, as the first page had it: values that come later do not flip the page under the person. */
  readonly table: () => boolean
  more(): void
  /** Reads on until it has them all, or as many as it keeps. */
  all(): void
  /** Reads again what could not be read. */
  retry(): void
}

export const kept = (entry: Entry): Entry => {
  const size = entry.omitted === undefined ? sizeOver(entry.value, MAX_KEPT, MAX_KEPT_FIELDS) : null
  if (!size) return entry
  // Said as its page would: past what the page shows, the size the page names.
  const page = onItsPage(entry.value)
  return typeof page === 'string'
    ? { key: entry.key, value: null, omitted: size, page }
    : { key: entry.key, value: null, omitted: page }
}

/** The fields an entry adds to what is gone over. */
const weight = (value: Json): number =>
  isObject(value) ? Object.keys(value).reduce((sum, key) => sum + weight(value[key]), 1) : 1

function taughtBy(entries: readonly Entry[]): Neighbours {
  const found = new Neighbours()
  for (const entry of entries) if (entry.omitted === undefined) found.add(entry.value as Json, entry.key)
  return found
}

export function createScope(channel: Channel, scope: string): ScopeData {
  let byKey = new Map<string, Entry>()
  let names: string[] = []
  /**
   * The place of the last change known of each key, here or gone: a change
   * heard late does not win over it. The other keys are as they were read, at
   * `readFrom`, or as they went, by `readAt` once places of keys gone were let
   * go. All -1 for a worker that does not say places.
   */
  let places = new Map<string, number>()
  let readAt = -1
  let readFrom = -1
  /** The newest place heard or read. */
  let newest = -1
  /** Places kept before those of keys gone are gone over again. */
  let sweepAt = 2 * MAX_ENTRIES
  /** Of the pages read, not of what is heard: an average does. */
  let fields = 0
  const [entries, setEntries] = createSignal<readonly Entry[]>([])
  const [total, setTotal] = createSignal(0)
  const [cursor, setCursor] = createSignal<string | null>(null)
  const [loaded, setLoaded] = createSignal(false)
  const [loading, setLoading] = createSignal(false)
  const [error, setError] = createSignal<string | null>(null)
  const [table, setTable] = createSignal(false)
  let wantAll = false
  let run = 0
  let retry: number | undefined
  let failures = 0
  /** The last read was of everything. */
  let again = true
  /** How many times everything was read: what was asked of a key before the last one may be older than it. */
  let whole = 0
  /** What was heard while a page was out: the page may be older. */
  let meanwhile: StateEvent[] = []

  let showTimer: number | undefined
  const show = () => {
    clearTimeout(showTimer)
    showTimer = undefined
    setEntries(names.flatMap((key) => byKey.get(key) ?? []))
  }
  const showSoon = () => {
    if (showTimer === undefined) showTimer = setTimeout(show, names.length > 500 ? 1000 : 300)
  }
  const [full, setFull] = createSignal(false)
  /** As many keys as fit in what is left, going by the ones before. */
  const room = (keys: number, spent: number) =>
    Math.floor(Math.min(MAX_ENTRIES - keys, keys ? ((MAX_FIELDS - spent) * keys) / spent : FIRST))

  /** Where `key` goes among the names, read the greatest first. */
  const place = (key: string): number => {
    let [low, high] = [0, names.length]
    while (low < high) {
      const middle = (low + high) >> 1
      if (byteOrder(names[middle], key) > 0) low = middle + 1
      else high = middle
    }
    return low
  }
  const complete = () => loaded() && cursor() === null

  /** It sorts past the keys read, and there are more. */
  const unread = (key: string) => untrack(cursor) !== null && place(key) >= names.length
  /** What a key holds at a place among the changes; null: it is not there. */
  const put = (key: string, entry: Entry | null, at: number | null) => {
    if (unread(key)) return
    places.set(key, at ?? -1)
    newest = Math.max(newest, at ?? -1)
    if (!entry) {
      if (byKey.delete(key)) names.splice(place(key), 1)
      if (places.size > sweepAt) forgetGone()
      return
    }
    if (!byKey.has(key)) names.splice(place(key), 0, key)
    byKey.set(key, entry)
    if (names.length <= MAX_ENTRIES) return
    // Keys keep coming: the last one goes back to what is not read.
    const last = names.pop() as string
    byKey.delete(last)
    places.delete(last)
    setCursor(names[names.length - 1])
    setFull(true)
  }
  /**
   * A scope whose keys come and go all day would keep the place of each. A
   * change is heard late by far less than `LATE`: the places of keys gone
   * before that are let go. When more came and went in that time, the oldest
   * go too, and a change of a key let go is read rather than judged (`take`).
   */
  const forgetGone = () => {
    const gone: number[] = []
    for (const [key, at] of places) if (!byKey.has(key)) gone.push(at)
    let below = newest - LATE
    if (gone.length > MAX_GONE) below = Math.max(below, gone.sort((a, b) => a - b)[gone.length - MAX_GONE / 2])
    for (const [key, at] of places) {
      if (byKey.has(key) || (at >= 0 && at >= below)) continue
      places.delete(key)
      readAt = Math.max(readAt, at)
    }
    sweepAt = Math.max(2 * MAX_ENTRIES, 2 * places.size)
  }

  /** The keys that came and went, by place: a count on its way may not have the last ones. */
  let moves: { order: number; by: number }[] = []
  let countedAt = -1
  /** Pages counted: how many keys there are, as asked before the last one, may be older than it. */
  let counts = 0
  /** A key came or went since the store was asked how many they are. */
  let moved = false
  const recount = (keys: number, order: number | null) => {
    moves = moves.filter((move) => order !== null && move.order > order)
    countedAt = order ?? -1
    setTotal(moves.reduce((n, move) => n + move.by, keys))
  }
  /**
   * A key asked for only to know how many there are, as any answer says it,
   * with when the count was first and last put in doubt; null once answered.
   * From when the store is asked they begin again, `last` with null.
   */
  let counting: { key: string; since: number; last: number | null } | null = null
  /** The count is checked when nothing puts it in doubt for this; twice as long after each check that found it right. */
  let countWait = QUIET
  let countTimer: number | undefined
  const checkCount = () => {
    countTimer = undefined
    if (!counting || counting.last === null) return
    const left = Math.min(counting.last + countWait, counting.since + MAX_UNCOUNTED) - Date.now()
    if (left > 0) countTimer = setTimeout(checkCount, left)
    else channel.doubts.check(who, counting.key)
  }
  const countOnceQuiet = (key: string) => {
    // With every key here, they are counted.
    if (untrack(cursor) === null) return
    const now = Date.now()
    counting ??= { key, since: now, last: now }
    counting.last = now
    countTimer ??= setTimeout(checkCount, countWait)
  }
  /**
   * Whether the count may be off after a change. Deleting what is not there is
   * told too, with nothing before it, and a null says nothing either. Without
   * a place, the count may have had it already.
   */
  const miscounts = ({ type, before, order }: StateEvent): boolean =>
    order === null ? type !== 'updated' : type === 'deleted' && before == null && order > countedAt
  const tally = (event: StateEvent) => {
    const { type, key, before, order } = event
    if (miscounts(event)) countOnceQuiet(key)
    const went = type === 'deleted' && (before != null || byKey.get(key)?.value === null)
    const came = type === 'created' || (order === null && type === 'updated' && !byKey.has(key) && !unread(key))
    const by = came ? 1 : went ? -1 : 0
    if (!by || (order !== null && order <= countedAt)) return
    moved = true
    if (order !== null) moves.push({ order, by })
    // A count is asked for after these were heard, so it has them.
    if (moves.length > MAX_MOVES) moves.shift()
    setTotal((n) => Math.max(0, n + by))
  }

  const held = (value: Json | undefined, key: string): Entry | null =>
    value === undefined ? null : kept({ key, value })
  /** Whether a change begins where the key was. */
  const follows = ({ key, before }: Pick<StateEvent, 'key' | 'before'>): boolean => {
    const known = byKey.get(key)
    if (!known) return before === undefined
    const was = held(before, key)
    if (!was) return false
    return known.omitted !== undefined || was.omitted !== undefined
      ? known.omitted !== undefined && was.omitted !== undefined
      : same(known.value, was.value)
  }
  /** Whether a change leaves the key otherwise than it found it; a value too large to compare is taken to. */
  const changes = ({ key, before, after }: StateEvent): boolean => {
    if (before === undefined || after === undefined) return before !== after
    const [was, now] = [held(before, key), held(after, key)]
    return !was || !now || was.omitted !== undefined || now.omitted !== undefined || !same(was.value, now.value)
  }
  /** When each key was last in doubt, the oldest first: more changes of it may be heard late, for as long as `LATE`. */
  const doubted = new Map<string, number>()
  const expectLate = (key: string) => {
    const now = Date.now()
    doubted.delete(key)
    doubted.set(key, now)
    for (const [old, at] of doubted) {
      if (doubted.size <= MAX_GONE && now - at < LATE / 1000) break
      doubted.delete(old)
    }
  }
  const doubt = (key: string) => {
    expectLate(key)
    channel.doubts.doubt(who, key)
  }
  /** Keys to ask for once they are quiet, by when they were last heard of, the oldest first. */
  const quiet = new Map<string, number>()
  let quietTimer: number | undefined
  const checkQuiet = () => {
    quietTimer = undefined
    for (const [key, at] of quiet) {
      const left = at + QUIET - Date.now()
      if (left > 0) {
        quietTimer = setTimeout(checkQuiet, left)
        return
      }
      quiet.delete(key)
      channel.doubts.check(who, key)
    }
  }
  const checkOnceQuiet = (key: string) => {
    quiet.delete(key)
    quiet.set(key, Date.now())
    quietTimer ??= setTimeout(checkQuiet, QUIET)
  }

  /** Takes a change, unless a later one was. `replayed`: it was heard while a page was out, which may have it. */
  const take = (event: StateEvent, replayed = false) => {
    const { key, after, order } = event
    if (unread(key)) return
    const own = places.get(key)
    const last = own ?? readAt
    const placed = order !== null && last >= 0
    if (placed && order > last) {
      put(key, held(after, key), order)
      if (key !== counting?.key) channel.doubts.settle(who, key)
    } else if (placed) {
      // Heard late. Or the store is asked: it is later than that, or it goes on from what is here (the places
      // went back: a store's clock, a failover), or its key's place was let go and it is newer than the read.
      const unsure =
        !precedes(order, last) || (own === undefined && order > readFrom) || (follows(event) && changes(event))
      if (!replayed && unsure) doubt(key)
    } else {
      // As for one key (`useKey`); and what was heard meanwhile may be in the page or not.
      if (replayed || !follows(event)) doubt(key)
      // It was in doubt, so this one may have come late, to a value that is again what it began from.
      else if (Date.now() - (doubted.get(key) ?? 0) < LATE / 1000) checkOnceQuiet(key)
      put(key, held(after, key), order)
    }
  }

  /** `all`: from the start, as far as it had read; what is on screen stays until then. Else the next page. */
  const read = async (all: boolean) => {
    const mine = ++run
    again = all
    clearTimeout(retry)
    retry = undefined
    meanwhile = []
    setLoading(true)
    try {
      const want = all ? Math.max(FIRST, names.length) : 1
      const found: { entry: Entry; order: number | null }[] = []
      let [held, spent] = all ? [0, 0] : [names.length, fields]
      let at = all ? null : untrack(cursor)
      let page: PageRead
      let first: number | null = null
      do {
        const limit = Math.max(1, Math.min(NEXT, all ? want - found.length : NEXT, held ? room(held, spent) : NEXT))
        page = await state.entries(scope, { cursor: at, limit, reverse: true })
        if (mine !== run) return
        for (const entry of page.entries.map(kept)) {
          found.push({ entry, order: page.order })
          held++
          spent += weight(entry.value)
        }
        at = page.next
        first ??= page.order
      } while (at !== null && found.length < want && room(held, spent) > 0)
      if (all) {
        byKey = new Map()
        names = []
        places = new Map()
        readAt = readFrom = first ?? -1
        sweepAt = 2 * MAX_ENTRIES
        whole++
      }
      newest = Math.max(newest, first ?? -1)
      for (const { entry, order } of found) {
        if (!byKey.has(entry.key)) names.push(entry.key)
        byKey.set(entry.key, entry)
        places.set(entry.key, order ?? -1)
        // An answer about it that was asked for before this may be older.
        asked.delete(entry.key)
      }
      fields = spent
      setFull(at !== null && room(held, spent) <= 0)
      setCursor(at)
      counts++
      recount(page.total, page.order)
      for (const event of meanwhile) {
        if (miscounts(event)) countOnceQuiet(event.key)
        take(event, true)
      }
      show()
      if (!untrack(loaded)) setTable(shapeOf(untrack(entries)).table)
      setLoaded(true)
      setError(null)
      failures = 0
    } catch (err) {
      if (mine === run) {
        setError(readable(err))
        // What is on screen is from before: it is read again, less and less often. The next page waits for the person.
        if (all) retry = setTimeout(() => void read(true), Math.min(30_000, 1000 * 2 ** failures++))
        else wantAll = false
      }
    } finally {
      if (mine === run) {
        setLoading(false)
        meanwhile = []
        channel.doubts.go()
        if (wantAll) more()
      }
    }
  }
  const more = () => {
    if (untrack(loading) || retry !== undefined || !untrack(loaded) || untrack(cursor) === null || untrack(full)) return
    void read(false)
  }

  /** The keys the store is being asked for, less the ones heard of since. */
  let asked = new Set<string>()
  const who: Doubter = {
    scope: () => scope,
    busy: () => untrack(loading),
    asked(keys) {
      asked = new Set(keys)
      moved = false
      // What was heard until now is in the answer.
      for (const key of keys) quiet.delete(key)
      const recounts = counting !== null && asked.has(counting.key)
      if (counting && recounts) counting = { key: counting.key, since: Date.now(), last: null }
      const before = whole
      const counted = counts
      return (page, sent, checked) => {
        if (recounts && counting?.last === null) counting = null
        const again = (key: string) => (checked.has(key) ? channel.doubts.check : channel.doubts.doubt)(who, key)
        const found = new Map(page.entries.map((entry) => [entry.key, entry]))
        for (const key of sent) {
          const last = places.get(key) ?? readAt
          const newer = page.order === null || last < 0 ? null : page.order >= last
          if (before !== whole && !newer) {
            // Everything was read since. Or the places went back: a read asked now tells.
            channel.doubts.doubt(who, key)
            continue
          }
          if (!asked.has(key) && !newer) {
            // As for one key (`useKey`).
            if (newer === null) again(key)
            continue
          }
          const entry = found.get(key)
          const now = entry ? kept(entry) : null
          // Of two values too large to keep there is no telling. Else it has a change that is still to be heard.
          const large = now?.omitted !== undefined && byKey.get(key)?.omitted !== undefined
          if (page.order === null && !large && !follows({ key, before: entry?.value })) expectLate(key)
          put(key, now, page.order)
        }
        // A page that came since was asked for later, and counted them too.
        if (counted !== counts && (page.order === null || page.order < countedAt)) return showSoon()
        if (page.order !== null || !moved) {
          const was = untrack(total)
          recount(page.total, page.order)
          if (recounts) countWait = untrack(total) === was ? Math.min(MAX_UNCOUNTED, 2 * countWait) : QUIET
        } else if (sent.length) countOnceQuiet(sent[0])
        showSoon()
      }
    },
  }

  createEffect(on(channel.epoch, (epoch) => epoch && void read(true)))
  onCleanup(
    channel.listen((event) => {
      if (event.scope !== scope) return
      if (untrack(loading)) meanwhile.push(event)
      tally(event)
      if (!untrack(loaded)) return
      asked.delete(event.key)
      take(event)
      showSoon()
    }),
  )
  onCleanup(() => {
    run++
    clearTimeout(showTimer)
    clearTimeout(retry)
    clearTimeout(quietTimer)
    clearTimeout(countTimer)
    channel.doubts.forget(who)
  })

  const neighbours = createMemo(() => taughtBy(entries()))
  return {
    scope,
    entries,
    total: () => (complete() ? entries().length : total()),
    loaded,
    loading,
    error,
    old: () => error() !== null && again && loaded(),
    complete,
    full,
    neighbours,
    shape: createMemo(() => shapeOf(entries())),
    table,
    more,
    all() {
      wantAll = true
      more()
    },
    retry: () => void read(again),
  }
}

// ── Shared by the pages ─────────────────────────────────────────────────────

const open = new Map<string, { data: ScopeData; users: number; close: () => void }>()

/**
 * What the values of a scope teach about one of them: as the open page of the
 * scope has them, else its first keys, read once. Whatever happens to them
 * after changes nothing about the types, and is not followed.
 */
export function useNeighbours(scope: string): () => Neighbours {
  if (open.has(scope)) return useScope(scope).neighbours
  const [found, setFound] = createSignal(new Neighbours())
  let read = false
  createEffect(() => {
    if (read || !pages.epoch()) return
    read = true
    state.entries(scope, { limit: FIRST }).then(
      ({ entries }) => setFound(taughtBy(entries.map(kept))),
      () => {}, // The types are guessed from the value alone.
    )
  })
  return found
}

/** The scope's data while the caller is there; a page over another of the same scope reads nothing again. */
export function useScope(scope: string): ScopeData {
  let held = open.get(scope)
  if (!held) {
    held = createRoot((close) => ({ data: createScope(pages, scope), users: 0, close }))
    open.set(scope, held)
  }
  const mine = held
  mine.users++
  onCleanup(() => {
    if (--mine.users) return
    open.delete(scope)
    mine.close()
  })
  return mine.data
}
