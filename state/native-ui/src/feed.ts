/**
 * What the app saw change since it began to watch. It holds no more than the
 * person can scroll through: the fields that changed, never whole values, so a
 * busy store with large values cannot fill the VM. Counts are exact, and every
 * number it gives is of changes that arrived, never an estimate.
 */

import type { JsonObject } from '@iii-dev/native-ui'
import { clip, count, plural } from './format'
import { at, has, isObject, isOver, type Json, type Path, put, same } from './json'

export type ChangeType = 'created' | 'updated' | 'deleted'

/** One `state::on-changed`, as the worker sends it. */
export interface StateEvent {
  type: ChangeType
  scope: string
  key: string
  /** undefined: nothing there (created). */
  before: Json | undefined
  /** undefined: nothing there (deleted). */
  after: Json | undefined
  /** The function that wrote it, else its worker. */
  writer: string | null
  /** Its place among the store's changes, which are heard in any order; null: the worker does not say. */
  order: number | null
}

/** An event read field by field; null when it is not one. */
export function readEvent(payload: unknown): StateEvent | null {
  if (!isObject(payload)) return null
  const { event_type, scope, key, writer, order } = payload
  const type = typeof event_type === 'string' && event_type.startsWith('state:') ? event_type.slice(6) : ''
  if (type !== 'created' && type !== 'updated' && type !== 'deleted') return null
  if (typeof scope !== 'string' || typeof key !== 'string') return null
  const by = isObject(writer) ? (writer.function_id ?? writer.worker_name) : null
  return {
    type,
    scope,
    key,
    // Absent and null are told apart by the kind of change: a stored null is a value.
    before: type === 'created' ? undefined : (payload.old_value ?? null),
    after: type === 'deleted' ? undefined : (payload.new_value ?? null),
    writer: typeof by === 'string' && by ? by : null,
    order: typeof order === 'number' ? order : null,
  }
}

// ── What changed, small enough to keep ──────────────────────────────────────

/** Fields kept per change; the row says how many more there were. */
const MAX_FIELDS = 3
const MAX_TEXT = 120
/**
 * Fields compared per change. A value of a few megabytes has hundreds of
 * thousands, and going over them all would pass the time the host gives a step.
 */
const MAX_COMPARED = 20_000

export interface Change {
  before: Json | undefined
  after: Json | undefined
  /** Fields that changed and are not in `before` and `after`. */
  more: number
  /** Only the first `MAX_COMPARED` fields were compared: there may be more. */
  cut?: boolean
  /** The places that changed, the ones in `more` aside. */
  paths: Path[]
  /** What each of them became, as JSON; undefined: nothing there; null: too long to keep. */
  ends: (string | null | undefined)[]
}

const MAX_END = 1000

function endOf(value: Json | undefined): string | null | undefined {
  if (value === undefined) return undefined
  return isOver(value, MAX_END, 100) ? null : JSON.stringify(value)
}

/**
 * A value small enough for a line, that reads there as the whole one would: a
 * cut text, an object's first keys (the host writes three, and an ellipsis for
 * a fourth), and how many items a list has.
 */
function small(value: Json | undefined): Json | undefined {
  if (typeof value === 'string') return clip(value, MAX_TEXT)
  if (Array.isArray(value)) return plural(value.length, 'item')
  if (!isObject(value)) return value
  const out: JsonObject = {}
  for (const key of Object.keys(value).slice(0, 4)) put(out, key, 0)
  return out
}

/** Both sides of a change, small. Two long texts are cut around where they begin to differ, or they would read the same. */
function smallPair(a: Json | undefined, b: Json | undefined): [Json | undefined, Json | undefined] {
  if (typeof a === 'string' && typeof b === 'string' && Math.max(a.length, b.length) > MAX_TEXT) {
    let same = 0
    while (same < a.length && same < b.length && a[same] === b[same]) same++
    let from = same > MAX_TEXT / 2 ? same - 20 : 0
    // Not in the middle of an emoji.
    if (/^[\udc00-\udfff]/.test(a.slice(from, from + 1))) from--
    const cut = (text: string) => clip(from ? `…${text.slice(from)}` : text, MAX_TEXT)
    return [cut(a), cut(b)]
  }
  return [small(a), small(b)]
}

/**
 * The places where two values differ, in the order of the old one: the first
 * `most`, and how many there are. Objects are compared by key and lists of one
 * length by position; a list that grew or shrank is one change, since what its
 * items became is a guess. It stops after comparing `compared` fields, and
 * says so (`cut`).
 */
export function changedPaths(
  before: Json | undefined,
  after: Json | undefined,
  most = Number.POSITIVE_INFINITY,
  compared = Number.POSITIVE_INFINITY,
): { paths: Path[]; total: number; cut: boolean } {
  const paths: Path[] = []
  let total = 0
  // One path, stepped in and out of: a copy for every field of a large value would take the step's whole time.
  const path: (string | number)[] = []
  let left = compared
  const step = (a: Json | undefined, b: Json | undefined, name: string | number) => {
    if (--left < 0 || a === b) return
    path.push(name)
    walk(a, b)
    path.pop()
  }
  const walk = (a: Json | undefined, b: Json | undefined) => {
    if (Array.isArray(a) && Array.isArray(b) && a.length === b.length) {
      for (let i = 0; i < a.length && left >= 0; i++) step(a[i], b[i], i)
    } else if (isObject(a) && isObject(b)) {
      for (const key of Object.keys(a)) step(a[key], has(b, key) ? b[key] : undefined, key)
      for (const key of Object.keys(b)) if (!has(a, key)) step(undefined, b[key], key)
    } else {
      total++
      if (paths.length < most) paths.push([...path])
    }
  }
  if (before !== after) walk(before, after)
  return { paths, total, cut: left < 0 }
}

/** The part of an event worth keeping: what its first changed fields were and are. */
export function changeOf(event: StateEvent): Change {
  const { before, after } = event
  if (event.type !== 'updated')
    return { before: small(before), after: small(after), more: 0, paths: [[]], ends: [endOf(after)] }
  const { paths, total, cut } = changedPaths(before, after, MAX_FIELDS, MAX_COMPARED)
  const ends = paths.map((path) => endOf(at(after, path)))
  if (cut && !paths.length) return { before: undefined, after: undefined, more: 0, cut, paths, ends }
  // Written again with the value it had: the host says "No change".
  if (!paths.length) return { before: null, after: null, more: 0, paths, ends }
  if (!paths[0].length) {
    const [was, is] = smallPair(before, after)
    return { before: was, after: is, more: 0, paths, ends }
  }
  const was: JsonObject = {}
  const is: JsonObject = {}
  const labels = labelsOf(paths)
  paths.forEach((path, i) => {
    const [a, b] = smallPair(at(before, path), at(after, path))
    graft(was, labels[i], a)
    graft(is, labels[i], b)
  })
  return { before: was, after: is, more: total - paths.length, paths, ends, ...(cut ? { cut } : {}) }
}

/** Whether the `i`th place a change touched still holds, in `now`, what it left there: only then it is the last to have written it. */
export function stands({ paths, ends }: Change, i: number, now: Json | undefined): boolean {
  const end = ends[i]
  return end !== null && same(at(now, paths[i]), end === undefined ? undefined : (JSON.parse(end) as Json))
}

/**
 * The names of each path's steps. An index becomes part of a key (`items[0]`):
 * a list with holes would show every item before it as changed. Unless a field
 * is called just that, and one would be written inside the other: then an
 * index is a step of its own, which no field beside it can be.
 */
function labelsOf(paths: readonly Path[]): string[][] {
  const labels = (joined: boolean) =>
    paths.map((path) => {
      const names: string[] = []
      for (const step of path) {
        if (typeof step === 'number' && joined && names.length) names[names.length - 1] += `[${step}]`
        else names.push(typeof step === 'number' ? `[${step}]` : step)
      }
      return names
    })
  const short = labels(true)
  const inside = (a: string[], b: string[]) => a.every((name, i) => b[i] === name)
  return short.some((a, i) => short.some((b, j) => i !== j && inside(a, b))) ? labels(false) : short
}

/** Puts `value` at `path` inside `tree`. */
function graft(tree: JsonObject, path: readonly string[], value: Json | undefined): void {
  if (value === undefined) return
  const names = [...path]
  const last = names.pop() as string
  let at = tree
  for (const name of names) {
    if (!has(at, name)) put(at, name, {})
    at = at[name] as JsonObject
  }
  put(at, last, value)
}

// ── The feed ────────────────────────────────────────────────────────────────

export interface FeedRow {
  /** Unique, in the order they came. */
  id: number
  type: ChangeType
  scope: string
  key: string
  /** When it arrived, epoch ms. */
  at: number
  writer: string | null
  change: Change
  /** Its place among the store's changes; null when the worker does not say. */
  order: number | null
  /** Which stretch of watching it came in: between two of different ones the app was not watching. */
  watch: number
}

/** Microseconds a change may be heard after a later one. Past them, it is the clock that was set back. */
export const LATE = 10_000_000

/** Whether a change happened before another one of the same store, going by their places. */
export const precedes = (place: number, other: number): boolean => place < other && other - place < LATE

/** Whether a row goes under another one that was heard before it. */
const under = (row: FeedRow, other: FeedRow): boolean =>
  row.order !== null && other.order !== null && precedes(row.order, other.order)

/** Puts a change in a list, the newest first: under the later ones heard before it. */
function insert(rows: FeedRow[], row: FeedRow): void {
  let i = 0
  while (i < rows.length && under(row, rows[i])) i++
  rows.splice(i, 0, row)
}

/** Two lists as one, the newest first; `heard` came after `before`. */
function merged(heard: readonly FeedRow[], before: readonly FeedRow[]): FeedRow[] {
  const out: FeedRow[] = []
  let i = 0
  for (const row of heard) {
    while (i < before.length && under(row, before[i])) out.push(before[i++])
    out.push(row)
  }
  return [...out, ...before.slice(i)]
}

/** Rows kept; older ones are dropped, and counted. */
export const MAX_ROWS = 500
/** Scopes whose activity is kept: a store may make one per session, all day. */
const MAX_SCOPES = 2000
const SECOND = 1000
export const WINDOW = 60
/** A scope's bars: twelve of five seconds. */
const SCOPE_BARS = 12
const SCOPE_EVERY = 5 * SECOND

interface Beat {
  /** The second it began, epoch ms. */
  at: number
  created: number
  updated: number
  deleted: number
}

interface ScopePulse {
  /** The last change, epoch ms. */
  last: number
  changes: number
  /** Arrivals by 5 s stretch: its start → how many. */
  stretches: Map<number, number>
}

const total = (n: Record<ChangeType, number>) => n.created + n.updated + n.deleted

export class Feed {
  /** When it began to watch, this time: no count reaches further back. */
  private since: number
  private watch = 0
  /** How long nobody watched before each stretch, ms. */
  private readonly away: number[] = [0]
  private stoppedAt: number | null = null
  private nextId = 1
  private rows: FeedRow[] = []
  private held: FeedRow[] = []
  /** Of each scope, by kind: more came than `held` keeps. */
  private heldCounts = new Map<string, Record<ChangeType, number>>()
  private droppedRows = 0
  private beats: Beat[] = []
  private pulses = new Map<string, ScopePulse>()
  private stopped = false

  constructor(now: number) {
    this.since = now
  }

  get paused(): boolean {
    return this.stopped
  }

  /** Nothing is heard from now on (the app went to the background, the engine is gone). */
  stop(now: number): void {
    this.stoppedAt ??= now
  }

  /**
   * Heard again. What the list shows did happen and stays; the counts and
   * "last changed" would speak for a time nobody watched, and start over.
   */
  start(now: number): void {
    if (this.stoppedAt === null) return
    this.away.push(Math.max(0, now - this.stoppedAt))
    this.watch++
    this.stoppedAt = null
    this.since = now
    this.beats = []
    this.pulses.clear()
  }

  /** How long nobody watched between two rows of the list, ms; 0 when somebody did. */
  awayBetween(newer: FeedRow, older: FeedRow): number {
    let ms = 0
    for (let i = older.watch + 1; i <= newer.watch; i++) ms += this.away[i]
    return ms
  }

  /** Counts a change and, unless paused, puts it on top of the list. */
  add(event: StateEvent, now: number): FeedRow {
    const second = Math.floor(now / SECOND) * SECOND
    let beat = this.beats[this.beats.length - 1]
    // A clock set back keeps counting in the last second it had.
    if (!beat || second > beat.at) {
      beat = { at: second, created: 0, updated: 0, deleted: 0 }
      this.beats.push(beat)
      if (this.beats.length > WINDOW) this.beats.shift()
    }
    beat[event.type]++

    let pulse = this.pulses.get(event.scope)
    if (!pulse) {
      pulse = { last: now, changes: 0, stretches: new Map() }
    }
    // Last in the map is the last to change, so the first is the one to forget.
    this.pulses.delete(event.scope)
    this.pulses.set(event.scope, pulse)
    if (this.pulses.size > MAX_SCOPES) this.pulses.delete(this.pulses.keys().next().value as string)
    pulse.last = now
    pulse.changes++
    const stretch = Math.floor(now / SCOPE_EVERY) * SCOPE_EVERY
    pulse.stretches.set(stretch, (pulse.stretches.get(stretch) ?? 0) + 1)
    if (pulse.stretches.size > SCOPE_BARS) {
      for (const start of pulse.stretches.keys())
        if (start <= stretch - SCOPE_BARS * SCOPE_EVERY) pulse.stretches.delete(start)
    }

    const { type, scope, key, writer, order } = event
    const row: FeedRow = {
      id: this.nextId++,
      type,
      scope,
      key,
      at: now,
      writer,
      change: changeOf(event),
      order,
      watch: this.watch,
    }
    if (this.stopped) {
      insert(this.held, row)
      const counts = this.heldCounts.get(scope) ?? { created: 0, updated: 0, deleted: 0 }
      counts[type]++
      this.heldCounts.set(scope, counts)
      if (this.held.length > MAX_ROWS) this.held.length = MAX_ROWS
    } else this.show([row])
    return row
  }

  /** `rows`: the newest first. */
  private show(rows: readonly FeedRow[]): void {
    for (let i = rows.length - 1; i >= 0; i--) insert(this.rows, rows[i])
    if (this.rows.length > MAX_ROWS) {
      this.droppedRows += this.rows.length - MAX_ROWS
      this.rows.length = MAX_ROWS
    }
  }

  /** The list stays as it is; what arrives is counted. */
  pause(): void {
    this.stopped = true
  }

  resume(): void {
    if (!this.stopped) return
    this.stopped = false
    this.droppedRows += this.waiting() - this.held.length
    this.show(this.held)
    this.held = []
    this.heldCounts = new Map()
  }

  /** The changes shown, the newest first, of one scope or all. */
  list(scope: string | null = null): FeedRow[] {
    return scope === null ? [...this.rows] : this.rows.filter((row) => row.scope === scope)
  }

  /** How many arrived since the pause, of one scope or all, of one kind or any. */
  waiting(scope: string | null = null, type: ChangeType | null = null): number {
    let n = 0
    for (const [name, counts] of this.heldCounts)
      if (scope === null || name === scope) n += type === null ? total(counts) : counts[type]
    return n
  }

  /** Changes that arrived and are no longer in the list, of any scope. */
  get dropped(): number {
    return this.droppedRows
  }

  /** The last change of a scope, epoch ms; null when none was seen. */
  lastOf(scope: string): number | null {
    return this.pulses.get(scope)?.last ?? null
  }

  /** The changes of one key since it began to watch, this time, the newest first. */
  ofKey(scope: string, key: string): FeedRow[] {
    return this.recent(scope).filter((row) => row.key === key)
  }

  /** The changes of a scope since it began to watch, this time, the newest first. */
  recent(scope: string): FeedRow[] {
    const mine = (r: FeedRow) => r.scope === scope && r.watch === this.watch
    return merged(this.held.filter(mine), this.rows.filter(mine))
  }

  /** How many changes a scope had since it began to watch. */
  changesOf(scope: string): number {
    return this.pulses.get(scope)?.changes ?? 0
  }

  /** The scopes that changed, the most active first, then the latest. */
  scopes(): string[] {
    return [...this.pulses].sort((a, b) => b[1].changes - a[1].changes || b[1].last - a[1].last).map(([name]) => name)
  }

  /**
   * The scopes of the changes listed or held: the most active since it began
   * to watch this time first, then the others by their latest change.
   */
  listedScopes(): string[] {
    const out = this.scopes()
    const seen = new Set(out)
    for (const row of [...this.held, ...this.rows]) {
      if (seen.has(row.scope)) continue
      seen.add(row.scope)
      out.push(row.scope)
    }
    return out
  }

  /** Writes in the minute up to now, or since it began to watch when that is less. */
  rate(now: number): { writes: number; seconds: number } {
    const from = now - WINDOW * SECOND
    let writes = 0
    for (const beat of this.beats) if (beat.at > from) writes += total(beat)
    return { writes, seconds: Math.min(WINDOW, Math.max(1, Math.ceil((now - this.since) / SECOND))) }
  }

  /**
   * A minute by seconds, for a live Chart: the last bar is the last second
   * that had a change, and the host moves them from there. null before the
   * first change.
   */
  minute(): { at: number; updated: number[]; created: number[]; deleted: number[] } | null {
    const at = this.beats[this.beats.length - 1]?.at
    if (at === undefined) return null
    const series = {
      at,
      updated: new Array<number>(WINDOW).fill(0),
      created: new Array<number>(WINDOW).fill(0),
      deleted: new Array<number>(WINDOW).fill(0),
    }
    for (const beat of this.beats) {
      const i = WINDOW - 1 - (at - beat.at) / SECOND
      if (i < 0) continue
      series.updated[i] = beat.updated
      series.created[i] = beat.created
      series.deleted[i] = beat.deleted
    }
    return series
  }

  /** A scope's last minute by five seconds, for its row; null when nothing was seen. */
  pulse(scope: string): { at: number; every: number; bars: number[] } | null {
    const pulse = this.pulses.get(scope)
    if (!pulse) return null
    const at = Math.max(...pulse.stretches.keys())
    const bars = Array.from(
      { length: SCOPE_BARS },
      (_, i) => pulse.stretches.get(at - (SCOPE_BARS - 1 - i) * SCOPE_EVERY) ?? 0,
    )
    return { at, every: SCOPE_EVERY, bars }
  }
}

/** `44 writes a minute`, or what was seen before a whole minute passed. null with nothing to say. */
export function rateText(rate: { writes: number; seconds: number }): { value: string; unit: string } {
  const noun = rate.writes === 1 ? 'write' : 'writes'
  return {
    value: count(rate.writes),
    unit: rate.seconds >= WINDOW ? `${noun} a minute` : `${noun} in ${rate.seconds} s`,
  }
}
