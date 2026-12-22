/**
 * Messages the queue knows nothing about, read side by side: which field
 * names one, which one tells them apart, which have expired, and the one
 * that is not like the others. Everything here is seen in the messages
 * themselves; what is not clear is not said.
 */

import type { Hue, JsonValue, ValueHint } from '@iii-dev/native-ui'
import type { Letter } from './api'
import { type Clock, whenText } from './time'

type Fields = Record<string, JsonValue>
export const fieldsOf = (data: JsonValue | undefined): Fields | null =>
  data && typeof data === 'object' && !Array.isArray(data) ? data : null

const TITLES = [
  'to',
  'email',
  'recipient',
  'address',
  'phone',
  'name',
  'title',
  'subject',
  'warehouse',
  'user',
  'customer',
  'key',
  'path',
  'url',
  'file',
]
const KINDS = ['template', 'type', 'kind', 'event', 'action', 'category', 'status', 'topic']
const SECONDS = ['order', 'order_id', 'number', 'reference', 'invoice', 'id']
const EXPIRES = /^(expires?(_?at|_?on)?|expiry|valid_?until|deadline)$/i
const ISO = /^\d{4}-\d\d-\d\dT\d\d:\d\d/
const EMAIL = /^[^@\s]+@[^@\s]+$/
const KIND_HUES: readonly Hue[] = ['blue', 'teal', 'amber', 'purple', 'green', 'rose']
/** So many must agree before one of them is odd. */
const ENOUGH = 8

/** The instant a value is, when it is one: ISO text, or epoch seconds or milliseconds in a field that says so. */
export function instantOf(value: JsonValue | undefined): number | null {
  if (typeof value === 'string') return ISO.test(value) ? Date.parse(value) || null : null
  if (typeof value !== 'number' || value < 1e9) return null
  return value < 1e11 ? value * 1000 : value
}

export interface Kind {
  value: string
  hue: Hue
  count: number
}

/** Why one is not like the others. */
export interface Odd {
  field: string
  /** After the field or its value: `has no dot after the @`. */
  says: string
  /** `All the others have one.` */
  others: string
  /** Once it is put right, after the field: `has a dot after the @`. */
  right: string
}

interface Seen {
  name: string
  /** How many have it, also as null. */
  count: number
  types: Map<string, number>
  /** Each text and how many have it. */
  texts: Map<string, number>
  numbers: number[]
  /** Distinct values. */
  distinct: Set<string>
}

/** Why some of them gave up: their last errors, alike but for the numbers and names in them. */
export interface Reason {
  key: string
  /** As the first of them said it. */
  text: string
  count: number
}

/** What a group of messages has in common. */
export interface Reading {
  title: string | null
  kind: string | null
  second: string | null
  expires: string | null
  kinds: Kind[]
  /** The most common first; empty when no error was kept. */
  reasons: Reason[]
  odd: Map<string, Odd>
  fields: Map<string, Seen>
  count: number
}

const typeOf = (v: JsonValue): string => (v === null ? 'null' : Array.isArray(v) ? 'list' : typeof v)

function look(letters: readonly Letter[]): Map<string, Seen> {
  const all = new Map<string, Seen>()
  for (const letter of letters) {
    for (const [name, value] of Object.entries(fieldsOf(letter.data) ?? {})) {
      let seen = all.get(name)
      if (!seen) {
        seen = { name, count: 0, types: new Map(), texts: new Map(), numbers: [], distinct: new Set() }
        all.set(name, seen)
      }
      const type = typeOf(value)
      seen.count++
      seen.types.set(type, (seen.types.get(type) ?? 0) + 1)
      seen.distinct.add(JSON.stringify(value))
      if (typeof value === 'string') seen.texts.set(value, (seen.texts.get(value) ?? 0) + 1)
      if (typeof value === 'number') seen.numbers.push(value)
    }
  }
  return all
}

const mostly = (seen: Seen | undefined, type: string, of: number): seen is Seen =>
  !!seen && (seen.types.get(type) ?? 0) >= of * 0.8

function titleOf(fields: Map<string, Seen>, count: number): string | null {
  for (const name of TITLES) {
    const seen = fields.get(name)
    if (mostly(seen, 'string', count) && (count === 1 || seen.distinct.size > 1)) return name
  }
  const texts = [...fields.values()].filter((f) => mostly(f, 'string', count) && !EXPIRES.test(f.name))
  // The one that tells most of them apart, the first among equals.
  const best = texts.reduce<Seen | null>((a, b) => (!a || b.distinct.size > a.distinct.size ? b : a), null)
  return best && (count === 1 || best.distinct.size > count / 2) ? best.name : null
}

function kindOf(fields: Map<string, Seen>, count: number, title: string | null): string | null {
  const fits = (seen: Seen | undefined): seen is Seen =>
    mostly(seen, 'string', count) &&
    seen.name !== title &&
    seen.texts.size > 1 &&
    seen.texts.size <= KIND_HUES.length &&
    seen.texts.size * 2 <= count
  for (const name of KINDS) if (fits(fields.get(name))) return name
  return [...fields.values()].find(fits)?.name ?? null
}

/** The rules one can break when all the others keep them. */
function oddOf(letter: Letter, fields: Map<string, Seen>, count: number): Odd | null {
  const others = count - 1
  const data = fieldsOf(letter.data)
  if (others < ENOUGH || !data) return null
  for (const [name, seen] of fields) {
    const value = data[name]
    const rest = (n: number | undefined) => (n ?? 0) >= others
    if (value === undefined) {
      if (rest(seen.count))
        return { field: name, says: 'is not there', others: 'All the others have it.', right: 'is there' }
      continue
    }
    const type = typeOf(value)
    // It is alone in its type, and the others are all of one.
    if (seen.count === count && seen.types.size === 2 && seen.types.get(type) === 1) {
      const says = type === 'null' ? 'is empty' : `is ${TYPE_NAMES[type] ?? type}`
      const other = [...seen.types.keys()].find((t) => t !== type) as string
      const kind = TYPE_NAMES[other] ?? other
      return { field: name, says, others: `In all the others it is ${kind}.`, right: `is ${kind}` }
    }
    if (typeof value !== 'string' || !rest(seen.types.get('string'))) continue
    const alone = (keeps: (text: string) => boolean) => {
      if (keeps(value)) return false
      let kept = 0
      for (const [text, n] of seen.texts) if (keeps(text)) kept += n
      return kept >= others
    }
    if (alone((t) => t.trim() !== ''))
      return { field: name, says: 'is empty', others: 'All the others have it.', right: 'is not empty' }
    if (alone((t) => EMAIL.test(t)))
      return { field: name, says: 'is not an address', others: 'All the others are.', right: 'is an address' }
    if (alone((t) => /@[^@]*\.[^@.]+$/.test(t))) {
      return {
        field: name,
        says: 'has no dot after the @',
        others: 'All the others have one.',
        right: 'has a dot after the @',
      }
    }
    if (alone((t) => instantOf(t) !== null))
      return { field: name, says: 'is not a time', others: 'All the others are.', right: 'is a time' }
  }
  return null
}

const TYPE_NAMES: Record<string, string> = {
  string: 'text',
  number: 'a number',
  boolean: 'yes or no',
  list: 'a list',
  object: 'a group of fields',
  null: 'empty',
}

/** An error without what changes from one message to the next: addresses, ids, numbers. */
export const reasonKey = (letter: Letter): string | null =>
  letter.error?.trim()
    ? letter.error
        .trim()
        .toLowerCase()
        .replace(/\S+@\S+/g, '@')
        .replace(/\b[0-9a-f-]*\d[0-9a-f-]{7,}\b/g, '#')
        .replace(/\d+/g, '#')
    : null

function reasonsOf(letters: readonly Letter[]): Reason[] {
  const all = new Map<string, Reason>()
  for (const letter of letters) {
    const key = reasonKey(letter)
    if (key === null) continue
    const known = all.get(key)
    if (known) known.count++
    else all.set(key, { key, text: (letter.error as string).trim(), count: 1 })
  }
  return [...all.values()].sort((a, b) => b.count - a.count)
}

/**
 * The data with its fields in the order a person reads them: what tells it from the others, its kind, the plain
 * ones, then lists and objects. The worker stores them by name.
 */
export function arranged(data: JsonValue, reading: Reading): JsonValue {
  const fields = fieldsOf(data)
  if (!fields) return data
  const first = [reading.title, reading.kind, reading.second]
  const rank = (name: string) => {
    const i = first.indexOf(name)
    if (i >= 0) return i
    const v = fields[name]
    return v !== null && typeof v === 'object' ? first.length + 1 : first.length
  }
  const names = Object.keys(fields)
  return Object.fromEntries(
    names
      .map((name, i) => [name, rank(name), i] as const)
      .sort((a, b) => a[1] - b[1] || a[2] - b[2])
      .map(([name]) => [name, fields[name] as JsonValue]),
  )
}

/** What a group has in common. `known`: the kinds it had before, which keep their colours. */
export function readTogether(letters: readonly Letter[], known: readonly string[] = []): Reading {
  const count = letters.length
  const fields = look(letters)
  const title = titleOf(fields, count)
  const kind = kindOf(fields, count, title)
  const expires = [...fields.keys()].find((name) => EXPIRES.test(name)) ?? null
  const left = (name: string) => fields.has(name) && name !== title && name !== kind && name !== expires
  const second = SECONDS.find(left) ?? null
  const order = [...known]
  const hue = (value: string): Hue => {
    if (!order.includes(value)) order.push(value)
    return KIND_HUES[order.indexOf(value) % KIND_HUES.length]
  }
  const kinds = kind
    ? [...(fields.get(kind)?.texts ?? [])]
        .sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : 1))
        .map(([value, n]) => ({ value, count: n, hue: hue(value) }))
    : []
  const odd = new Map<string, Odd>()
  for (const letter of letters) {
    const why = oddOf(letter, fields, count)
    if (why) odd.set(letter.id, why)
  }
  return { title, kind, second, expires, kinds, reasons: reasonsOf(letters), odd, fields, count }
}

/** The same group with one message's data changed: whether it is like the others now. */
export const withData = (letters: readonly Letter[], id: string, data: JsonValue): Letter[] =>
  letters.map((l) => (l.id === id ? { ...l, data } : l))

/** What a message is called: its telling field, else its id. */
export function titleText(letter: Letter, r: Reading): string {
  const value = r.title ? fieldsOf(letter.data)?.[r.title] : typeof letter.data === 'string' ? letter.data : undefined
  if (typeof value === 'string' && value.trim()) return value.length > 120 ? `${value.slice(0, 120)}…` : value
  return typeof value === 'number' ? String(value) : letter.id
}

export function kindText(letter: Letter, r: Reading): string | null {
  const value = r.kind ? fieldsOf(letter.data)?.[r.kind] : null
  return typeof value === 'string' ? value : null
}

export const hueOf = (letter: Letter, r: Reading): Hue => {
  const value = kindText(letter, r)
  return r.kinds.find((k) => k.value === value)?.hue ?? 'none'
}

/** When it stops being good for anything, or null. */
export const expiryOf = (letter: Letter, r: Reading): number | null =>
  r.expires ? instantOf(fieldsOf(letter.data)?.[r.expires]) : null
export const isExpired = (letter: Letter, r: Reading, now: number): boolean => {
  const at = expiryOf(letter, r)
  return at !== null && at <= now
}

/** `password-reset` when all that have expired are of one kind and all of that kind have. */
export function expiredKind(letters: readonly Letter[], r: Reading, now: number): string | null {
  const gone = letters.filter((l) => isExpired(l, r, now))
  const kind = gone.length ? kindText(gone[0], r) : null
  const all = r.kinds.find((k) => k.value === kind)
  return all && all.count === gone.length && gone.every((l) => kindText(l, r) === kind) ? all.value : null
}

/** A value in a few words. */
export function shortText(value: JsonValue | undefined, clock: Clock, now: number): string {
  if (value === null || value === undefined) return 'empty'
  if (typeof value === 'boolean') return value ? 'yes' : 'no'
  if (Array.isArray(value)) return value.length === 1 ? '1 item' : `${value.length} items`
  if (typeof value === 'object') return `${Object.keys(value).length} fields`
  const at = typeof value === 'string' ? instantOf(value) : null
  if (at !== null) return whenText(clock, at, now)
  const text = String(value)
  return text.length > 60 ? `${text.slice(0, 60)}…` : text
}

const words = (name: string): string => name.replace(/_/g, ' ')

/** The line under a message's name: its kind, and what else tells it apart. */
export function underText(letter: Letter, r: Reading, clock: Clock, now: number): string {
  const data = fieldsOf(letter.data)
  if (!data) return letter.calls ?? ''
  const kind = kindText(letter, r)
  const at = expiryOf(letter, r)
  if (at !== null && at <= now) return [kind, `expired ${whenText(clock, at, now)}`].filter(Boolean).join(' · ')
  if (kind !== null || r.second) {
    const second = r.second ? data[r.second] : undefined
    const said =
      r.second && second !== undefined && second !== null ? `${words(r.second)} ${shortText(second, clock, now)}` : null
    if (kind !== null || said) return [kind, said].filter(Boolean).join(' · ')
  }
  // No field says what it is: the first ones do, a yes or a no after the others.
  const flag = (v: JsonValue | undefined) => Number(v === null || typeof v === 'boolean')
  return Object.entries(data)
    .filter(([name, v]) => name !== r.title && (v === null || typeof v !== 'object'))
    .sort((a, b) => flag(a[1]) - flag(b[1]))
    .slice(0, 2)
    .map(([name, v]) => `${words(name)} ${shortText(v, clock, now)}`)
    .join(' · ')
}

/** Everything a search looks at. */
export const searchText = (letter: Letter): string =>
  (typeof letter.data === 'string' ? letter.data : JSON.stringify(letter.data)).toLowerCase()

const decimalsOf = (n: number): number => Math.min((String(n).split('.')[1] ?? '').length, 6)
const moneyLike = (numbers: readonly number[]): boolean =>
  numbers.length > 1 && numbers.some((n) => !Number.isInteger(n)) && numbers.every((n) => decimalsOf(n) <= 2)

/** What the others have in this field, in a few words. */
function noteOf(value: JsonValue, seen: Seen | undefined, count: number): string {
  if (Array.isArray(value)) return value.length === 1 ? '1 item' : `${value.length} items`
  if (value !== null && typeof value === 'object') return `${Object.keys(value).length} fields`
  if (seen && count > 1) {
    if (seen.count === count && seen.distinct.size === 1) return `same in all ${count}`
    if (typeof value === 'number' && moneyLike(seen.numbers)) {
      const sum = seen.numbers.reduce((a, b) => a + b, 0)
      return `average ${(sum / seen.numbers.length).toFixed(2)}`
    }
    const few = seen.texts.size
    if (typeof value === 'string' && few > 1 && few <= KIND_HUES.length && few * 2 <= count) return `one of ${few}`
  }
  if (value === null) return 'empty'
  if (typeof value === 'string') return instantOf(value) !== null ? 'time' : 'text'
  return typeof value === 'number' ? 'number' : 'yes or no'
}

/** What to say at the end of each field, and what can go in the ones with few answers; `odd`: the one in amber. */
export function hintsFor(data: JsonValue, r: Reading, odd?: Odd): ValueHint[] {
  return Object.entries(fieldsOf(data) ?? {}).map(([name, value]) => {
    const seen = r.fields.get(name)
    const hint: ValueHint = { path: [name], note: noteOf(value, seen, r.count) }
    if (name === odd?.field) hint.tone = 'attention'
    if (name === r.kind) hint.options = r.kinds.map((k) => ({ value: k.value, label: k.value, hue: k.hue }))
    if (typeof value === 'number' && seen && moneyLike(seen.numbers)) hint.decimals = 2
    return hint
  })
}
