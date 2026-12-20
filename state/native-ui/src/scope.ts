/** One scope's keys and values, read a page at a time and kept by what is heard. */

import { createEffect, createMemo, createRoot, createSignal, on, onCleanup, untrack } from '@iii-dev/native-ui'
import { readable, state } from './api'
import type { StateEvent } from './feed'
import { byteOrder, isObject, isOver, type Json, same } from './json'
import { Neighbours } from './kinds'
import { type Channel, pages } from './live'
import { type Entry, type Shape, shapeOf } from './shape'
import { SETTLE } from './values'

/** The first page decides table or list, and teaches the types. */
const FIRST = 100
const NEXT = 500
/** Kept at most, in keys and in fields: each write goes over them all, in one step of the VM. */
export const MAX_ENTRIES = 2000
const MAX_FIELDS = 24_000
/** A value with more text or more fields than this is not kept in a list; its page reads it on its own. */
const MAX_KEPT = 200_000
const MAX_KEPT_FIELDS = 3000
/** Keys asked again at a time, when what was heard of them does not add up. */
const MAX_ASKED = 20

export interface ScopeData {
  readonly scope: string
  /** In the worker's order of keys. */
  readonly entries: () => readonly Entry[]
  /** Keys in the scope. */
  readonly total: () => number
  /** The first page came. */
  readonly loaded: () => boolean
  readonly loading: () => boolean
  readonly error: () => string | null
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
  reload(): void
}

export const kept = (entry: Entry): Entry =>
  entry.omitted === undefined && isOver(entry.value, MAX_KEPT, MAX_KEPT_FIELDS)
    ? { key: entry.key, value: null, omitted: { bytes: JSON.stringify(entry.value).length, floor: true } }
    : entry

/** The fields an entry adds to what is gone over. */
const weight = (value: Json): number =>
  isObject(value) ? Object.keys(value).reduce((sum, key) => sum + weight(value[key]), 1) : 1

export function createScope(channel: Channel, scope: string): ScopeData {
  let byKey = new Map<string, Entry>()
  let order: string[] = []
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
  /** What was heard while a page was out: the page may be older. */
  let meanwhile: StateEvent[] = []

  let showTimer: number | undefined
  const show = () => {
    clearTimeout(showTimer)
    showTimer = undefined
    setEntries(order.flatMap((key) => byKey.get(key) ?? []))
  }
  const showSoon = () => {
    if (showTimer === undefined) showTimer = setTimeout(show, order.length > 500 ? 1000 : 300)
  }
  const [full, setFull] = createSignal(false)
  /** As many keys as fit in what is left, going by the ones before. */
  const room = (keys: number, spent: number) =>
    Math.floor(Math.min(MAX_ENTRIES - keys, keys ? ((MAX_FIELDS - spent) * keys) / spent : FIRST))

  const place = (key: string): number => {
    let [low, high] = [0, order.length]
    while (low < high) {
      const middle = (low + high) >> 1
      if (byteOrder(order[middle], key) < 0) low = middle + 1
      else high = middle
    }
    return low
  }
  const complete = () => loaded() && cursor() === null

  /** It sorts past the keys read, and there are more. */
  const unread = (key: string) => untrack(cursor) !== null && place(key) >= order.length
  /** What a key holds now; null: it is not there. */
  const put = (key: string, entry: Entry | null) => {
    if (!entry) {
      if (byKey.delete(key)) order.splice(place(key), 1)
      return
    }
    if (!byKey.has(key)) {
      if (unread(key)) return
      order.splice(place(key), 0, key)
    }
    byKey.set(key, entry)
    if (order.length <= MAX_ENTRIES) return
    // Keys keep coming: the last one goes back to what is not read.
    byKey.delete(order.pop() as string)
    setCursor(order[order.length - 1])
    setFull(true)
  }
  /** `quiet`: a page already counted it. */
  const apply = ({ type, key, before, after }: StateEvent, quiet = false) => {
    const known = byKey.has(key)
    const past = unread(key)
    put(key, after === undefined ? null : kept({ key, value: after }))
    if (quiet) return
    if (after === undefined) {
      // One not read yet: it was there if it held something, since deleting what is not there is told too.
      if (known || before != null) setTotal((n) => Math.max(0, n - 1))
    } else if (!known && (type === 'created' || !past)) setTotal((n) => n + 1)
  }

  /** `again`: from the start, as far as it had read; what is on screen stays until then. Else the next page. */
  const read = async (again: boolean) => {
    const mine = ++run
    meanwhile = []
    setLoading(true)
    try {
      const want = again ? Math.max(FIRST, order.length) : 1
      const found: Entry[] = []
      let [held, spent] = again ? [0, 0] : [order.length, fields]
      let at = again ? null : untrack(cursor)
      let keys = 0
      do {
        const limit = Math.max(1, Math.min(NEXT, again ? want - found.length : NEXT, held ? room(held, spent) : NEXT))
        const page = await state.entries(scope, { cursor: at, limit })
        if (mine !== run) return
        for (const entry of page.entries.map(kept)) {
          found.push(entry)
          held++
          spent += weight(entry.value)
        }
        at = page.next
        keys = page.total
      } while (at !== null && found.length < want && room(held, spent) > 0)
      if (again) {
        byKey = new Map()
        order = []
      }
      for (const entry of found) {
        if (!byKey.has(entry.key)) order.push(entry.key)
        byKey.set(entry.key, entry)
      }
      fields = spent
      setFull(at !== null && room(held, spent) <= 0)
      setCursor(at)
      setTotal(keys)
      for (const event of meanwhile) apply(event, true)
      show()
      if (!untrack(loaded)) setTable(shapeOf(untrack(entries)).table)
      setLoaded(true)
      setError(null)
    } catch (err) {
      if (mine === run) setError(readable(err))
      wantAll = false
    } finally {
      if (mine === run) {
        setLoading(false)
        if (wantAll) more()
      }
    }
  }
  const more = () => {
    if (untrack(loading) || !untrack(loaded) || untrack(cursor) === null || untrack(full)) return
    void read(false)
  }

  /**
   * The keys whose last change did not begin where the one before ended: changes
   * made together are heard in any order, so the store is asked what they hold.
   */
  const doubted = new Set<string>()
  let doubtTimer: number | undefined
  /** The keys the store is being asked for. */
  let asking: readonly string[] = []
  /** A key came or went since the store was asked how many they are. */
  let moved = false
  const doubtSoon = () => {
    if (doubtTimer === undefined && doubted.size) doubtTimer = setTimeout(() => void settle(), 2 * SETTLE)
  }
  const settle = async () => {
    const mine = run
    const keys = [...doubted].slice(0, MAX_ASKED)
    for (const key of keys) doubted.delete(key)
    asking = keys
    moved = false
    try {
      const [count, ...found] = await Promise.all([
        // Past every key: only how many they are.
        state.entries(scope, { cursor: '\u{10ffff}', limit: 1 }),
        ...keys.map((key) => state.read(scope, key)),
      ])
      // A read of the whole that began since has them newer.
      if (mine === run) {
        keys.forEach((key, i) => {
          // Heard of again: what came may be older.
          if (!doubted.has(key)) put(key, found[i] && kept(found[i]))
        })
        if (!moved) setTotal(count.total)
        showSoon()
      }
    } catch {
      // What was heard last stays.
    }
    asking = []
    doubtTimer = undefined
    doubtSoon()
  }
  const follows = ({ key, before }: StateEvent): boolean => {
    const known = byKey.get(key)
    if (!known) return before === undefined || unread(key)
    if (before === undefined) return false
    const was = kept({ key, value: before })
    return known.omitted !== undefined || was.omitted !== undefined
      ? known.omitted !== undefined && was.omitted !== undefined
      : same(known.value, was.value)
  }

  createEffect(on(channel.epoch, (epoch) => epoch && void read(true)))
  onCleanup(
    channel.listen((event) => {
      if (event.scope !== scope) return
      if (untrack(loading)) meanwhile.push(event)
      if (asking.includes(event.key) || !follows(event)) doubted.add(event.key)
      if (event.type !== 'updated') moved = true
      apply(event)
      showSoon()
      doubtSoon()
    }),
  )
  onCleanup(() => {
    run++
    clearTimeout(showTimer)
    clearTimeout(doubtTimer)
  })

  const neighbours = createMemo(() => {
    const found = new Neighbours()
    for (const entry of entries()) if (entry.omitted === undefined) found.add(entry.value as Json, entry.key)
    return found
  })
  return {
    scope,
    entries,
    total: () => (complete() ? entries().length : total()),
    loaded,
    loading,
    error,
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
    reload: () => void read(true),
  }
}

// ── Shared by the pages ─────────────────────────────────────────────────────

const open = new Map<string, { data: ScopeData; users: number; close: () => void }>()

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
