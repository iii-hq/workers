/**
 * Whether a scope reads as a table, and the table's columns with how each
 * one's values are spread. Everything is worked out from the values loaded so
 * far, and says so when that is not all of them.
 */

import type { GridColumn, GridSummaryPart } from '@iii-dev/native-ui'
import { clip, count, decimal, fixed, plural, type Size, sizeText } from './format'
import { byteOrder, has, isObject, type Json } from './json'
import { amount, choicesOf, type Facts, fieldOrder, LABELS, labelOf, momentOf, Neighbours, optionsOf } from './kinds'

export interface Entry {
  key: string
  value: Json
  /** Set when the value is not here, because of its size. */
  omitted?: Size
  /** Not here, yet its page shows it: as it is, or as JSON to read only. */
  page?: 'value' | 'json'
}

/** A table needs at least this share of its values alike. */
const ALIKE = 0.8
/** A field in this share of the objects is one they have in common. */
const SHARED = 0.5
/** The key's column and these: a DataGrid takes 40. */
const MAX_FIELD_COLUMNS = 39
const BARS = 10

export const KEY_COLUMN = 'key'
/** A field may be called `key` too. */
export const columnId = (field: string) => `field:${field}`
export const fieldOf = (column: string) => (column.startsWith('field:') ? column.slice(6) : null)

export interface Shape {
  table: boolean
  /** In at least half of the objects, the most common first. */
  shared: string[]
  /** Every field some object has, the shared ones first. */
  fields: string[]
}

/** What the values look like together. Values the worker left out say nothing either way. */
export function shapeOf(entries: readonly Entry[]): Shape {
  const known = entries.filter((entry) => entry.omitted === undefined)
  const seen = new Map<string, number>()
  let objects = 0
  for (const { value } of known) {
    if (!isObject(value)) continue
    objects++
    for (const field of Object.keys(value)) seen.set(field, (seen.get(field) ?? 0) + 1)
  }
  const fields = [...seen].sort((a, b) => b[1] - a[1]).map(([field]) => field)
  const shared = fields.filter((field) => (seen.get(field) ?? 0) >= objects * SHARED)
  const alike = known.filter(({ value }) => {
    if (!isObject(value) || !shared.length) return false
    const own = Object.keys(value)
    const common = shared.filter((field) => has(value, field)).length
    return common / (own.length + shared.length - common) >= SHARED
  }).length
  return { table: known.length >= 2 && alike >= known.length * ALIKE, shared, fields }
}

/** A filter the person tapped in a summary. */
export type Filter =
  | { field: string; is: Json; label: string }
  | { field: string; from: number; to: number; last: boolean; label: string }

/** What a filter compares: a number, a moment, a list's length. */
function measure(value: Json | undefined, field: string): number | null {
  if (Array.isArray(value)) return value.length
  return momentOf(value, field) ?? (typeof value === 'number' ? value : null)
}

export function passes(entry: Entry, filter: Filter): boolean {
  if (!isObject(entry.value) || !has(entry.value, filter.field)) return false
  const value = entry.value[filter.field]
  if ('is' in filter) return value === filter.is
  const n = measure(value, filter.field)
  return n !== null && n >= filter.from && (filter.last ? n <= filter.to : n < filter.to)
}

export function sameFilter(a: Filter | null, b: Filter | null): boolean {
  return JSON.stringify(a) === JSON.stringify(b)
}

interface Bar {
  part: GridSummaryPart
  filter: Filter
}

/** Equal steps from the lowest to the highest, as bars that filter. `say` writes a bound. */
function bars(values: readonly number[], field: string, say: (n: number) => string, zone = ''): Bar[] {
  let low = Number.POSITIVE_INFINITY
  let high = Number.NEGATIVE_INFINITY
  for (const n of values) {
    if (n < low) low = n
    if (n > high) high = n
  }
  const step = (high - low) / BARS
  if (!(step > 0) || !Number.isFinite(step)) return []
  const whole = values.every(Number.isInteger)
  // Few whole numbers (1 to 5 items): a bar each, not ten with holes.
  const each = whole && high - low < BARS
  const size = each ? high - low + 1 : BARS
  const sizes = new Array<number>(size).fill(0)
  const start = (i: number) => low + i * step
  for (const n of values) {
    let i = each ? n - low : Math.min(size - 1, Math.floor((n - low) / step))
    // The division rounds: a bar counts what its filter lets through (`passes`).
    if (!each && i > 0 && n < start(i)) i--
    else if (!each && i < size - 1 && n >= start(i + 1)) i++
    sizes[i]++
  }
  return sizes.map((value, i) => {
    const from = each ? low + i : start(i)
    const to = each ? from : i === size - 1 ? high : start(i + 1)
    const label = each ? say(from) : `${say(from)} to ${say(to)}${zone}`
    return { part: { value, label }, filter: { field, from, to, last: each || i === size - 1, label } }
  })
}

/** The script never writes a local time (the host does): a bound says it is UTC. */
const minuteUtc = (at: number) => new Date(at).toISOString().slice(0, 16).replace('T', ' ')

export interface Column {
  field: string
  grid: GridColumn<Entry>
  /** The parts of the summary that filter, in order. */
  bars: Bar[]
}

export interface Table {
  columns: Column[]
  /** Fields there was no room for. */
  hidden: number
}

/** One closure per field, kept: a new one would make the grid go over every row. An object goes by its name. */
const readers = new Map<string, (entry: Entry) => Json | undefined>()
function reader(field: string) {
  let read = readers.get(field)
  if (!read) {
    read = (entry: Entry) => {
      const value = isObject(entry.value) && has(entry.value, field) ? entry.value[field] : undefined
      return isObject(value) ? (labelOf(value) ?? value) : value
    }
    readers.set(field, read)
  }
  return read
}

const different = (facts: Facts): string =>
  facts.texts.size === 1 ? 'all the same' : `${count(facts.texts.size)} different`

/** The columns of a table over `entries`, with `filter`'s bar picked. */
export function tableOf(
  entries: readonly Entry[],
  shape: Shape,
  neighbours: Neighbours,
  filter: Filter | null,
  complete: boolean,
): Table {
  // The fields most values have, in the order a key's page shows them.
  const shown = fieldOrder(shape.fields.slice(0, MAX_FIELD_COLUMNS), neighbours, [])
  // Of the keys read: the page's subtitle says how many of how many those are.
  const say = (text: string) => ({ kind: 'text' as const, text })
  const columns = shown.map((field): Column => {
    const facts = neighbours.get([field])
    const value = reader(field)
    const base = { id: columnId(field), title: field, value }
    if (!facts) return { field, grid: base, bars: [] }
    const picked = (list: Bar[]) => {
      const at = filter ? list.findIndex((bar) => sameFilter(bar.filter, filter)) : -1
      return at < 0 ? null : at
    }
    const rest = facts.seen - facts.nulls

    const choices = choicesOf(facts)
    if (choices) {
      const options = optionsOf(choices)
      const list = options.map(
        (option): Bar => ({
          part: {
            value: facts.texts.get(option.value) ?? 0,
            label: option.value,
            hue: option.hue,
            filter: option.value,
          },
          filter: { field, is: option.value, label: option.value },
        }),
      )
      const summary = { kind: 'split' as const, parts: list.map((bar) => bar.part), selected: picked(list) }
      return { field, grid: { ...base, type: 'choice', options, summary }, bars: list }
    }
    if (facts.toggles.yes + facts.toggles.no === rest && rest > 0) {
      const share = (facts.toggles.yes / rest) * 100
      // Never 0 % or 100 % when there is one of the other.
      const percent =
        share > 0 && share < 1 ? 'under 1' : share > 99 && share < 100 ? 'over 99' : String(Math.round(share))
      return { field, grid: { ...base, type: 'toggle', summary: say(`${percent}% yes`) }, bars: [] }
    }
    const numeric =
      facts.times === rest && rest > 0
        ? { detail: 'time', type: 'time' as const, say: minuteUtc }
        : facts.lists === rest && rest > 0
          ? { detail: 'list', type: 'number' as const, say: (n: number) => count(n) }
          : facts.numbers.count === rest && rest > 0
            ? { detail: 'number', type: 'number' as const, say: decimal }
            : null
    if (numeric) {
      const values: number[] = []
      for (const entry of entries) {
        const n = measure(value(entry), field)
        if (n !== null && Number.isFinite(n)) values.push(n)
      }
      const list = bars(values, field, numeric.say, numeric.detail === 'time' ? ' UTC' : '')
      list.forEach((bar, i) => {
        bar.part.filter = i
      })
      const grid: GridColumn<Entry> = { ...base, detail: numeric.detail, type: numeric.type }
      // Past eight the host writes the number as it is.
      const { decimals } = facts.numbers
      if (decimals && decimals <= 8 && numeric.detail === 'number') grid.decimals = decimals
      if (list.length) {
        grid.summary = {
          kind: 'bars',
          ...(numeric.detail === 'number' ? { hue: 'blue' as const } : {}),
          parts: list.map((bar) => bar.part),
          selected: picked(list),
        }
      } else if (values.length) grid.summary = say('all the same')
      return { field, grid, bars: list }
    }
    if (facts.textCount === rest && rest > 0) {
      return { field, grid: { ...base, summary: say(different(facts)) }, bars: [] }
    }
    const label = LABELS.find((name) => neighbours.get([field, name])?.textCount)
    const named = label && facts.objects === rest ? neighbours.get([field, label]) : undefined
    if (named) {
      return { field, grid: { ...base, detail: label, summary: say(different(named)) }, bars: [] }
    }
    const detail = facts.objects === rest && rest > 0 ? 'object' : rest === 0 ? undefined : 'mixed'
    return { field, grid: { ...base, detail, sortable: detail !== 'object' }, bars: [] }
  })
  const key: GridColumn<Entry> = { id: KEY_COLUMN, title: 'key', value: keyCell }
  const greatest = entries[0]?.key
  const least = entries[entries.length - 1]?.key
  // The worker sends keys in order, the greatest first, so the ends are the scope's once all are here.
  if (complete && entries.length > 1) key.summary = { kind: 'text', text: `${least} to ${greatest}` }
  key.width = keyWidth(entries, key.summary?.text ?? '')
  return { columns: [{ field: '', grid: key, bars: [] }, ...columns], hidden: shape.fields.length - shown.length }
}

/**
 * The key column fits the longest key read (and the ends under its title),
 * from KEY_LEAST to a text's KEY_MOST: the contract gives a text column 180
 * dp, and 4-digit keys beside a key's panel would hide the columns after it.
 * The host draws keys in a monospaced face; the ends are small text.
 */
const KEY_LEAST = 96
const KEY_MOST = 180
const KEY_PAD = 32
const KEY_CHAR = 8.5
const SMALL_CHAR = 6.5

function keyWidth(entries: readonly Entry[], ends: string): number {
  let longest = 0
  for (const entry of entries) {
    // Code points, not UTF-16 units; anything past KEY_MOST is cut by the host anyway.
    const length = entry.key.length < 64 ? [...entry.key].length : 64
    if (length > longest) longest = length
  }
  const need = Math.max(KEY_PAD + longest * KEY_CHAR, KEY_PAD + [...ends].length * SMALL_CHAR)
  return Math.min(KEY_MOST, Math.max(KEY_LEAST, Math.ceil(need / 8) * 8))
}

/** A value without fields has nothing for the columns: its key says what it is. */
const keyCell = (entry: Entry) =>
  entry.omitted === undefined && isObject(entry.value) ? entry.key : `${entry.key} · ${preview(entry)}`

// ── Order ───────────────────────────────────────────────────────────────────

/** What a value is ordered by, worked out once: a sort compares each one a dozen times. */
interface Sortable {
  entry: Entry
  /** A number, a moment or a list's length. */
  n: number | null
  /** Anything else. */
  text: string
}

/** Numbers before texts, nothing last in either direction; equal ones stay as they came. */
export function sortRows(rows: readonly Entry[], column: string, dir: 'asc' | 'desc'): Entry[] {
  const field = fieldOf(column)
  const sign = dir === 'desc' ? -1 : 1
  if (field === null) return [...rows].sort((a, b) => byteOrder(a.key, b.key) * sign)
  const read = reader(field)
  const some: Sortable[] = []
  const nothing: Entry[] = []
  for (const entry of rows) {
    const value = read(entry)
    if (value === undefined || value === null) {
      nothing.push(entry)
      continue
    }
    const n = measure(value, field)
    some.push({ entry, n, text: n === null && !isObject(value) ? String(value) : '' })
  }
  some.sort((a, b) => {
    if (a.n !== null && b.n !== null) return (a.n - b.n) * sign
    if (a.n !== null || b.n !== null) return a.n !== null ? -sign : sign
    return a.text < b.text ? -sign : a.text > b.text ? sign : 0
  })
  return [...some.map((one) => one.entry), ...nothing]
}

/** Whether a key, or a text or a number anywhere in its value, has `text` in it, whatever the case. */
export function finder(text: string): (entry: Entry) => boolean {
  const wanted = text.trim().toLowerCase()
  if (!wanted) return () => true
  const digits = /\d/.test(wanted)
  const holds = (value: Json): boolean => {
    if (typeof value === 'string') return value.toLowerCase().includes(wanted)
    if (typeof value === 'number') return digits && String(value).includes(wanted)
    if (Array.isArray(value)) return value.some(holds)
    return isObject(value) && Object.keys(value).some((field) => holds(value[field]))
  }
  return (entry) => entry.key.toLowerCase().includes(wanted) || holds(entry.value)
}

const nobody = new Neighbours()

/** One line for a key in a list: up to three of its fields, in the order its page shows them, or what it is. */
export function preview(entry: Entry, neighbours: Neighbours = nobody): string {
  if (entry.omitted !== undefined) {
    const size = sizeText(entry.omitted).replace(/^o/, 'O')
    if (entry.page === 'json') return `${size}: its page shows it as JSON, read-only`
    if (entry.page === 'value') return `${size}: shown on its page`
    return `Too large to show (${sizeText(entry.omitted)})`
  }
  const { value } = entry
  if (Array.isArray(value)) return plural(value.length, 'item')
  if (!isObject(value)) return clip(scalar(value), 120)
  const keys = Object.keys(value)
  const main: string[] = []
  /** Less to know a value by: a yes or no, and a time as it is stored. */
  const rest: string[] = []
  for (const key of keys.length > 12 ? keys : fieldOrder(keys, neighbours, [], value)) {
    const at = value[key]
    const text = isObject(at)
      ? labelOf(at)
      : at === null || typeof at === 'object'
        ? null
        : typeof at === 'number'
          ? amount(at, neighbours.get([key]))
          : scalar(at)
    if (!text || at === '') continue
    if (typeof at === 'boolean') rest.push(`${key}: ${text}`)
    else if (momentOf(at, key) !== null) rest.push(text)
    else if (main.push(clip(text, 40)) === 3) break
  }
  const parts = [...main, ...rest].slice(0, 3)
  if (parts.length) return parts.join(' · ')
  return keys.length ? `{ ${keys.slice(0, 3).join(', ')}${keys.length > 3 ? ', …' : ''} }` : 'Empty object'
}

const scalar = (value: Json) =>
  value === true ? 'yes' : value === false ? 'no' : value === '' ? 'Empty text' : String(value)

// ── Compared with the rest ──────────────────────────────────────────────────

/**
 * What stands out in a row against the rows loaded, in words; null when
 * nothing does. The number furthest from its column's average, when it is at
 * least twice it or at most half. `complete`: the rows are all there are.
 */
export function comparison(
  entry: Entry,
  rows: readonly Entry[],
  neighbours: Neighbours,
  table: Table,
  complete: boolean,
): string | null {
  if (!isObject(entry.value) || rows.length < 5) return null
  let best: { field: string; ratio: number; off: number; value: number; average: number } | null = null
  for (const { field, grid } of table.columns) {
    const value = field && has(entry.value, field) ? entry.value[field] : null
    if (grid.detail !== 'number' || typeof value !== 'number' || value <= 0) continue
    const facts = neighbours.get([field])
    const average = facts?.numbers.count ? facts.numbers.sum / facts.numbers.count : 0
    if (average <= 0) continue
    const ratio = value / average
    const off = Math.max(ratio, 1 / ratio)
    if (off >= 2 && (!best || off > best.off)) best = { field, ratio, off, value, average }
  }
  if (!best) return null
  const { field, ratio, value, average } = best
  // As the column writes them: two decimals for amounts.
  const say = (n: number) => (neighbours.get([field])?.numbers.decimals === 2 ? fixed(n, 2) : decimal(n))
  const above = ratio > 1
  const read = reader(field)
  let further = 0
  for (const row of rows) {
    const other = read(row)
    if (typeof other === 'number' && (above ? other > value : other < value)) further++
  }
  const percent = ratio * 100
  const size = above
    ? `${decimal(Math.round(ratio * 10) / 10)} times`
    : `${percent < 1 ? 'under 1' : decimal(Math.round(percent))}% of`
  const soFar = `the ${count(rows.length)} keys read so far`
  const of = complete ? '' : ` of ${soFar}`
  const others = further === 0 ? `None${of} is` : further === 1 ? `Only 1${of} is` : `${count(further)}${of} are`
  return `${field} is ${size} the average of ${say(average)}${complete ? '' : ` in ${soFar}`}. ${others} ${above ? 'larger' : 'smaller'}.`
}

/** `214 keys, 7 fields in common`, or how much of it has been read. */
export function tableLine(shape: Shape, loaded: number, total: number): string {
  if (loaded < total) return `The first ${count(loaded)} of ${count(total)} keys`
  return `${plural(total, 'key')}, ${plural(shape.shared.length, 'field')} in common`
}
