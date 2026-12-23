/**
 * Messages the queue knows nothing about, read side by side: which field
 * names one, which one tells them apart, which have expired, and the one
 * that is not like the others. Everything here is seen in the messages
 * themselves; what is not clear is not said.
 */

import type { Hue, JsonValue, ValueHint } from '@iii-dev/native-ui'
import type { Cut, Letter } from './api'
import { type Clock, dayText, grouped, whenText } from './time'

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
const DOTTED = /@[^@]*\.[^@.]+$/
const KIND_HUES: readonly Hue[] = ['blue', 'teal', 'amber', 'purple', 'green', 'rose']
/** So many must agree before one of them is odd. */
const ENOUGH = 8

// Whoever sends the messages decides how long they are and how many fields they have, and a script that takes
// too long is stopped for good. So each look at them has an end.

/** The most characters of a text a rule reads: an address, a time or a name is never longer. */
const SHORT = 320
/** The characters all rules together read in one group. Past them no message is called odd. */
const BUDGET = 300_000
/** The fields read of one message; past them, only the ones with a name known here. */
const FIELDS = 40
/** The fields read of one group; past them, only the ones with a name known here. A field that all of them have is
 * among the first. */
const NAMES = 200
/** The most of an error that tells it from another. */
const ERROR = 300

/** The instant a value is, when it is one: ISO text, or epoch seconds or milliseconds in a field that says so. */
export function instantOf(value: JsonValue | undefined): number | null {
  if (typeof value === 'string') return value.length <= 40 && ISO.test(value) ? Date.parse(value) || null : null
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
  /** How many different values it has; each list and each object is its own. */
  different: number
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
  /** There is too much in them to say whether one is odd, or to read all their fields side by side. */
  uncompared: boolean
  fields: Map<string, Seen>
  count: number
}

const typeOf = (v: JsonValue): string => (v === null ? 'null' : Array.isArray(v) ? 'list' : typeof v)

const KNOWN = [...TITLES, ...KINDS, ...SECONDS, 'expires_at', 'expires', 'expiry', 'valid_until', 'deadline']

/** The fields of a message that are read with the others. */
function namesOf(data: Fields): string[] {
  const names = Object.keys(data)
  if (names.length <= FIELDS) return names
  const first = names.slice(0, FIELDS)
  return [...first, ...KNOWN.filter((name) => name in data && !first.includes(name))]
}

function look(letters: readonly Letter[]): { fields: Map<string, Seen>; all: boolean } {
  const all = new Map<string, Seen>()
  let left = false
  const others = new Map<Seen, Set<JsonValue>>()
  for (const letter of letters) {
    const data = fieldsOf(letter.data) ?? {}
    for (const name of namesOf(data)) {
      const value = data[name] as JsonValue
      let seen = all.get(name)
      if (!seen && all.size >= NAMES && !KNOWN.includes(name)) {
        left = true
        continue
      }
      if (!seen) {
        seen = { name, count: 0, types: new Map(), texts: new Map(), numbers: [], different: 0 }
        all.set(name, seen)
        others.set(seen, new Set())
      }
      const type = typeOf(value)
      seen.count++
      seen.types.set(type, (seen.types.get(type) ?? 0) + 1)
      if (typeof value === 'string') seen.texts.set(value, (seen.texts.get(value) ?? 0) + 1)
      else others.get(seen)?.add(value)
      if (typeof value === 'number') seen.numbers.push(value)
    }
  }
  for (const [seen, rest] of others) seen.different = seen.texts.size + rest.size
  return { fields: all, all: !left }
}

const mostly = (seen: Seen | undefined, type: string, of: number): seen is Seen =>
  !!seen && (seen.types.get(type) ?? 0) >= of * 0.8

function titleOf(fields: Map<string, Seen>, count: number): string | null {
  for (const name of TITLES) {
    const seen = fields.get(name)
    if (mostly(seen, 'string', count) && (count === 1 || seen.different > 1)) return name
  }
  const texts = [...fields.values()].filter((f) => mostly(f, 'string', count) && !EXPIRES.test(f.name))
  // The one that tells most of them apart, the first among equals.
  const best = texts.reduce<Seen | null>((a, b) => (!a || b.different > a.different ? b : a), null)
  return best && (count === 1 || best.different > count / 2) ? best.name : null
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

/** What one text breaks when all the others keep it. `keeps` is null where a text is too long to tell. */
interface Rule extends Omit<Odd, 'field'> {
  keeps: (text: string) => boolean | null
  /** It reads the text from end to end. */
  reads?: true
}
const RULES: readonly Rule[] = [
  {
    says: 'is empty',
    others: 'All the others have it.',
    right: 'is not empty',
    keeps: (t) => t.length > SHORT || t.trim() !== '',
  },
  {
    says: 'is not an address',
    others: 'All the others are.',
    right: 'is an address',
    keeps: (t) => t.length <= SHORT && EMAIL.test(t),
    reads: true,
  },
  {
    says: 'has no dot after the @',
    others: 'All the others have one.',
    right: 'has a dot after the @',
    keeps: (t) => (t.length > SHORT ? null : DOTTED.test(t)),
    reads: true,
  },
  {
    says: 'is not a time',
    others: 'All the others are.',
    right: 'is a time',
    keeps: (t) => instantOf(t) !== null,
  },
]

/** The only text of a field that breaks a rule, null when none or more than one does; undefined: out of budget. */
function alone(seen: Seen, rule: Rule, budget: { left: number }): string | null | undefined {
  let broken: string | null = null
  for (const [text, n] of seen.texts) {
    budget.left -= rule.reads ? Math.min(text.length, SHORT) + 1 : 1
    if (budget.left < 0) return undefined
    const kept = rule.keeps(text)
    if (kept) continue
    // The second one: nobody is alone in it, and there is no need to look at the rest.
    if (kept === null || n > 1 || broken !== null) return null
    broken = text
  }
  return broken
}

/** The one that breaks what all the others keep, field by field; null when there is too much to look at. */
function oddOf(letters: readonly Letter[], fields: Map<string, Seen>): Map<string, Odd> | null {
  const odd = new Map<string, Odd>()
  const count = letters.length
  if (count - 1 < ENOUGH) return odd
  const budget = { left: BUDGET }
  /** The first field that says it holds: the ones after it say the same again. */
  const add = (field: string, is: (value: JsonValue | undefined) => boolean, why: Omit<Odd, 'field'>) => {
    const it = letters.find((l) => {
      const data = fieldsOf(l.data)
      return !!data && is(data[field])
    })
    if (it && !odd.has(it.id)) odd.set(it.id, { field, ...why })
  }
  for (const [name, seen] of fields) {
    // One that has only its first fields here may have it all the same.
    if (seen.count === count - 1 && !letters.some((l) => l.cut.some((c) => !c.path.length))) {
      add(name, (v) => v === undefined, { says: 'is not there', others: 'All the others have it.', right: 'is there' })
    }
    if (seen.count !== count) continue
    // It is alone in its type, and the others are all of one.
    if (seen.types.size === 2) {
      const [[a, n], [b]] = [...seen.types]
      const [type, other] = n === 1 ? [a, b] : [b, a]
      if (seen.types.get(type) !== 1) continue
      const kind = TYPE_NAMES[other] ?? other
      add(name, (v) => v !== undefined && typeOf(v) === type, {
        says: type === 'null' ? 'is empty' : `is ${TYPE_NAMES[type] ?? type}`,
        others: `In all the others it is ${kind}.`,
        right: `is ${kind}`,
      })
      continue
    }
    if (seen.types.get('string') !== count) continue
    for (const rule of RULES) {
      const text = alone(seen, rule, budget)
      if (text === undefined) return null
      if (text === null) continue
      add(name, (v) => v === text, { says: rule.says, others: rule.others, right: rule.right })
      break
    }
  }
  return odd
}

const TYPE_NAMES: Record<string, string> = {
  string: 'text',
  number: 'a number',
  boolean: 'yes or no',
  list: 'a list',
  object: 'a group of fields',
  null: 'empty',
}

const reasonKeys = new WeakMap<Letter, string | null>()

/** The start of an error without what changes from one message to the next: addresses, ids, numbers. */
export function reasonKey(letter: Letter): string | null {
  let key = reasonKeys.get(letter)
  if (key === undefined) {
    key =
      (letter.error ?? '')
        .trim()
        .slice(0, ERROR)
        .toLowerCase()
        .split(/\s+/)
        // Word by word: over the whole text these would look at it once for each of its characters.
        .map((word) =>
          word.includes('@')
            ? '@'
            : word.replace(/[0-9a-f-]{8,}/g, (id) => (/\d/.test(id) ? '#' : id)).replace(/\d+/g, '#'),
        )
        .join(' ') || null
    reasonKeys.set(letter, key)
  }
  return key
}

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

/** The fields a person reads first in a group. */
export const firstOf = (r: Reading): (string | null)[] => [r.title, r.kind, r.second]

/**
 * The data with its fields in the order a person reads them: what tells it from the others, its kind, the plain
 * ones, then lists and objects. The worker stores them by name.
 */
export function arranged(data: JsonValue, first: readonly (string | null)[]): JsonValue {
  const fields = fieldsOf(data)
  if (!fields) return data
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
  const { fields, all } = look(letters)
  const title = titleOf(fields, count)
  const kind = kindOf(fields, count, title)
  const expires = [...fields.keys()].find((name) => EXPIRES.test(name)) ?? null
  const left = (name: string) => fields.has(name) && name !== title && name !== kind && name !== expires
  const second = SECONDS.find(left) ?? null
  const odd = oddOf(letters, fields)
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
  return {
    title,
    kind,
    second,
    expires,
    kinds,
    reasons: reasonsOf(letters),
    odd: odd ?? new Map(),
    uncompared: odd === null || !all,
    fields,
    count,
  }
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

/** `10,000 items`, of all there are: `of` when only the start of them is here. */
const sizeText = (value: JsonValue[] | Fields, of?: number): string => {
  const n = of ?? (Array.isArray(value) ? value : Object.keys(value)).length
  const what = Array.isArray(value) ? 'item' : 'field'
  return `${grouped(n)} ${n === 1 ? what : `${what}s`}`
}

/** A value in a few words. `of`: how much there is of one that was cut. */
export function shortText(value: JsonValue | undefined, clock: Clock, now: number, of?: number): string {
  if (value === null || value === undefined) return 'empty'
  if (typeof value === 'boolean') return value ? 'yes' : 'no'
  if (typeof value === 'object') return sizeText(value, of)
  const at = typeof value === 'string' ? instantOf(value) : null
  if (at !== null) return whenText(clock, at, now)
  const text = String(value)
  return text.length > 60 ? `${text.slice(0, 60)}…` : text
}

const words = (name: string): string => name.replace(/_/g, ' ')

/** What a row says beside the hour of a message: the day before it, when that is not today. */
export function dated(letter: Letter, said: string | null, clock: Clock, now: number): string {
  const at = timeOf(letter)
  return [at === null ? null : dayText(clock, at, now), said].filter(Boolean).join(' · ')
}

/** The line under a message's name: its kind, and what else tells it apart. */
export function underText(letter: Letter, r: Reading, clock: Clock, now: number): string {
  const data = fieldsOf(letter.data)
  if (!data) return letter.calls ?? ''
  const kind = kindText(letter, r)
  const short = (name: string) =>
    shortText(data[name], clock, now, letter.cut.find(({ path }) => path.length === 1 && path[0] === name)?.of)
  const at = expiryOf(letter, r)
  if (at !== null && at <= now) return [kind, `expired ${whenText(clock, at, now)}`].filter(Boolean).join(' · ')
  if (kind !== null || r.second) {
    const second = r.second ? data[r.second] : undefined
    const said = r.second && second !== undefined && second !== null ? `${words(r.second)} ${short(r.second)}` : null
    if (kind !== null || said) return [kind, said].filter(Boolean).join(' · ')
  }
  // No field says what it is: the first ones do, a yes or a no after the others.
  const flag = (name: string) => Number(data[name] === null || typeof data[name] === 'boolean')
  return namesOf(data)
    .filter((name) => name !== r.title && (data[name] === null || typeof data[name] !== 'object'))
    .sort((a, b) => flag(a) - flag(b))
    .slice(0, 2)
    .map((name) => `${words(name)} ${short(name)}`)
    .join(' · ')
}

/** Something of a message that is too long to show whole: its start, and how much of it that is. */
export interface Part {
  /** The field it is in; null: the message itself. */
  field: string | null
  value: JsonValue
  /** `The first 200 of 10,000 rows` */
  said: string
}

const weights = new WeakMap<Letter, number>()

/** A field with a name of its own takes so many bytes more than are in the message. */
const NAMED = 64
/** And each value: a list of small ones takes many times the bytes it has in the message. */
const VALUE = 10
/** Of a long list its first ones say how much is in each. */
const SAMPLE = 50
function valuesIn(value: JsonValue): number {
  if (!value || typeof value !== 'object') return 1
  const all = Array.isArray(value) ? value : Object.values(value)
  const some = all.slice(0, SAMPLE)
  const n = some.reduce<number>((sum, v) => sum + valuesIn(v ?? null), 0)
  return 1 + (some.length ? (n * all.length) / some.length : 0)
}

/** About how many bytes of a message are here. */
export function weightOf(letter: Letter): number {
  let bytes = weights.get(letter)
  if (bytes === undefined) {
    const fields = Object.keys(fieldsOf(letter.data) ?? {}).length
    bytes = letter.cut.length ? JSON.stringify(letter.data).length : letter.bytes
    // Messages of a few fields have the same ones, and share their names.
    bytes += NAMED * Math.max(0, fields - FIELDS) + VALUE * valuesIn(letter.data)
    weights.set(letter, bytes)
  }
  return bytes
}

/** When it was sent, or when it gave up where nothing says that: the order of the list. */
export const timeOf = (l: Letter): number | null => l.sentAt ?? l.failedAt
/** Whether anything says when these were sent. */
export const toldSent = (letters: readonly Letter[]): boolean => letters.some((l) => l.sentAt !== null)

/** Whether `now`, read without what it holds, is the message `was`: it may have gone back and given up again. */
export const sameLetter = (was: Letter, now: Letter): boolean =>
  was.bytes === now.bytes &&
  was.attempts === now.attempts &&
  was.sentAt === now.sentAt &&
  was.failedAt === now.failedAt &&
  was.error === now.error &&
  was.tries.length === now.tries.length

const unitOf = (value: JsonValue | undefined): string =>
  typeof value === 'string'
    ? 'characters'
    : !Array.isArray(value)
      ? 'fields'
      : value.every((item) => fieldsOf(item))
        ? 'rows'
        : 'items'

/** How much of `data` shows where this was cut. `inside`: say in what, when that is not the field itself. */
function cutText(data: JsonValue, { path, kept, of }: Cut, inside: number): string {
  const at = (path as (string | number)[]).reduce<JsonValue | undefined>(
    (v, step) => (v as Record<string | number, JsonValue> | undefined)?.[step],
    data,
  )
  const where = path.length > inside ? ` in ${path.slice(inside).join('.')}` : ''
  return `The first ${grouped(kept)} of ${grouped(of)} ${unitOf(at)}${where}`
}

/** What a message holds: the part that is all here, to show and change field by field, and what is only its start. */
export function partsOf(letter: Pick<Letter, 'data' | 'cut'>): { whole: JsonValue | undefined; parts: Part[] } {
  const { data, cut } = letter
  if (!cut.length) return { whole: data, parts: [] }
  const fields = fieldsOf(data)
  const all = cut.filter((c) => !c.path.length).map((c) => cutText(data, c, 0))
  if (!fields)
    return { whole: undefined, parts: [{ field: null, value: data, said: all[0] ?? cutText(data, cut[0], 0) }] }
  const long = new Map<string, Cut[]>()
  for (const c of cut) {
    const name = c.path[0]
    if (typeof name === 'string') long.set(name, [...(long.get(name) ?? []), c])
  }
  const left = Object.entries(fields).filter(([name]) => !long.has(name))
  return {
    whole: left.length ? Object.fromEntries(left) : undefined,
    parts: [
      ...[...long].map(([field, cuts]) => ({
        field,
        value: fields[field],
        said: cuts.length === 1 ? cutText(data, cuts[0], 1) : 'Only the start of it',
      })),
      // Its own fields are cut too: they are as many as show above.
      ...all.map((said) => ({ field: null, value: null, said })),
    ],
  }
}

/** The start of something as text: a row to a line, and no end, as it has more. */
export function startText(value: JsonValue): string {
  if (typeof value === 'string') return `${value}…`
  if (!Array.isArray(value)) return `${JSON.stringify(value, null, 2).replace(/\n\}$/, '')}\n  …`
  return ['[', ...value.map((item) => `  ${JSON.stringify(item)},`), '  …'].join('\n')
}

const searchTexts = new WeakMap<Letter, string>()

/** Everything a search looks at, written once: it is asked again at each letter typed. */
export function searchText(letter: Letter): string {
  let text = searchTexts.get(letter)
  if (text === undefined) {
    text = (typeof letter.data === 'string' ? letter.data : JSON.stringify(letter.data)).toLowerCase()
    searchTexts.set(letter, text)
  }
  return text
}

/** So many bytes of messages are written for a search in one go: a list that is full takes several. */
const SEARCHED = 300_000

/** Writes what a search looks at, for some of them. False: not of all of them yet. */
export function readySearch(letters: readonly Letter[]): boolean {
  let left = SEARCHED
  for (const letter of letters) {
    if (searchTexts.has(letter)) continue
    if (left <= 0) return false
    left -= weightOf(letter)
    searchText(letter)
  }
  return true
}

/** So many values at most are looked at in one message. */
const VALUES = 2000

/**
 * The top fields that hold a whole number a script can't write to the last digit (above 2^53): what is on the
 * screen is not what is stored. `''` is the data itself.
 */
export function tooLong(data: JsonValue | undefined): string[] {
  let left = VALUES
  const has = (v: JsonValue | undefined): boolean => {
    if (left-- <= 0) return false
    if (typeof v === 'number') return Number.isInteger(v) && !Number.isSafeInteger(v)
    return v !== null && typeof v === 'object' && Object.values(v).some((inside) => has(inside as JsonValue))
  }
  const fields = fieldsOf(data)
  return fields ? Object.keys(fields).filter((name) => has(fields[name])) : has(data) ? [''] : []
}

const decimalsOf = (n: number): number => Math.min((String(n).split('.')[1] ?? '').length, 6)
const moneyLike = (numbers: readonly number[]): boolean =>
  numbers.length > 1 && numbers.some((n) => !Number.isInteger(n)) && numbers.every((n) => decimalsOf(n) <= 2)

/** What the others have in this field, in a few words. All of the value is here: one that was cut is not among these. */
function noteOf(value: JsonValue, seen: Seen | undefined, count: number): string {
  if (value !== null && typeof value === 'object') return sizeText(value)
  if (seen && count > 1) {
    if (seen.count === count && seen.different === 1) return `same in all ${count}`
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
