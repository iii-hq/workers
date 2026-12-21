/**
 * What a value's fields are, read from the value and from its neighbours (the
 * other values of the page), never declared: a string that takes the same few
 * values everywhere is a choice, a number that can only be a moment is a time.
 * Doubt leaves the JSON type as it is.
 */

import type { JsonObject, ValueHint, ValueOption } from '@iii-dev/native-ui'
import { count, decimal, fixed } from './format'
import { has, hasUnsafeNumber, isObject, type Json, type Path, put } from './json'

export type Hue = 'blue' | 'purple' | 'teal' | 'green' | 'amber' | 'rose'
const HUES: readonly Hue[] = ['blue', 'purple', 'teal', 'green', 'amber', 'rose']

const MIN_CHOICES = 2
const MAX_CHOICES = 8
/** A longer text is prose, even when it repeats. */
const MAX_CHOICE_CHARS = 40
/** How deep and how many fields one value teaches. */
const MAX_DEPTH = 4
const MAX_FIELDS = 200

// ── Moments ─────────────────────────────────────────────────────────────────

/** 2001-09-09 to 2099-12-03, in epoch ms. */
const EPOCH_FROM = 1e12
const EPOCH_TO = 4.1e12
const TIME_WORDS = new Set(
  'at ts time timestamp date datetime when created updated modified deleted expires expired expiry seen started ended finished completed scheduled until since deadline due'.split(
    ' ',
  ),
)
const RFC3339 = /^(\d{4})-(\d{2})-(\d{2})[Tt ](\d{2}):(\d{2}):(\d{2})(?:\.\d+)?(?:[Zz]|[+-](\d{2}):(\d{2}))$/

/** `createdAt`, `last_seen`, `expires-at`: one of its words says it is a moment. */
function soundsLikeTime(name: string): boolean {
  return name
    .replace(/([a-z0-9])([A-Z])/g, '$1 $2')
    .toLowerCase()
    .split(/[^a-z]+/)
    .some((word) => TIME_WORDS.has(word))
}

/** A date, a time and an offset that exist (no 2026-13-40T25:00:00Z). */
export function isMomentText(text: string): boolean {
  const m = text.length <= 40 ? RFC3339.exec(text) : null
  if (!m) return false
  const [year, month, day, hour, minute, second] = m.slice(1, 7).map(Number)
  const days = new Date(Date.UTC(year, month, 0)).getUTCDate()
  return (
    month >= 1 &&
    month <= 12 &&
    day >= 1 &&
    day <= days &&
    hour <= 23 &&
    minute <= 59 &&
    second <= 60 &&
    Number(m[7] ?? 0) <= 23 &&
    Number(m[8] ?? 0) <= 59
  )
}

/** The moment `value` is under the field `name`, in epoch ms; null when it may be something else. */
export function momentOf(value: Json | undefined, name: string): number | null {
  if (typeof value === 'number') {
    return Number.isInteger(value) && value >= EPOCH_FROM && value < EPOCH_TO && soundsLikeTime(name) ? value : null
  }
  if (typeof value !== 'string' || !isMomentText(value)) return null
  const at = Date.parse(value.replace(' ', 'T').toUpperCase())
  return Number.isFinite(at) ? at : null
}

// ── What the neighbours say ─────────────────────────────────────────────────

/** A field across the values that have it. */
export interface Facts {
  name: string
  /** How many values have the field, null included. */
  seen: number
  nulls: number
  toggles: { yes: number; no: number }
  times: number
  numbers: { count: number; sum: number; whole: number; decimals: number }
  /** Text → how many have it; stops growing once there are too many to be a choice. */
  texts: Map<string, number>
  textCount: number
  /** Some text is too long, or has a line break: prose. */
  prose: boolean
  lists: number
  objects: number
  /** Objects with a name, a title or a label: they read as that text. */
  labelled: number
}

function factsFor(name: string): Facts {
  return {
    name,
    seen: 0,
    nulls: 0,
    toggles: { yes: 0, no: 0 },
    times: 0,
    numbers: { count: 0, sum: 0, whole: 0, decimals: 0 },
    texts: new Map(),
    textCount: 0,
    prose: false,
    lists: 0,
    objects: 0,
    labelled: 0,
  }
}

/** Past this many different texts a field is free text; the exact count still goes to a table's summary. */
const MAX_TEXTS = 5000

function learnOne(facts: Facts, value: Json): void {
  facts.seen++
  if (value === null) facts.nulls++
  else if (typeof value === 'boolean') facts.toggles[value ? 'yes' : 'no']++
  else if (momentOf(value, facts.name) !== null) facts.times++
  else if (typeof value === 'number') {
    facts.numbers.count++
    facts.numbers.sum += value
    if (Number.isInteger(value)) facts.numbers.whole++
    else facts.numbers.decimals = Math.max(facts.numbers.decimals, decimalsOf(value))
  } else if (typeof value === 'string') {
    facts.textCount++
    if (value.length > MAX_CHOICE_CHARS || /[\r\n]/.test(value)) facts.prose = true
    const had = facts.texts.get(value)
    if (had !== undefined || facts.texts.size < MAX_TEXTS) facts.texts.set(value, (had ?? 0) + 1)
  } else if (Array.isArray(value)) facts.lists++
  else {
    facts.objects++
    if (labelOf(value) !== null) facts.labelled++
  }
}

/** What an object may be called by, the first it has. */
export const LABELS = ['name', 'title', 'label']
export const labelOf = (value: JsonObject): string | null => {
  for (const field of LABELS) {
    const text = has(value, field) ? value[field] : null
    if (typeof text === 'string' && text.trim()) return text
  }
  return null
}

/** Past twelve digits it is what binary made of the number, not its decimals (0.1 + 0.2). */
export function decimalsOf(n: number): number {
  const [digits, power = '0'] = String(Number(n.toPrecision(12))).split('e')
  return Math.max(0, (digits.split('.')[1]?.length ?? 0) - Number(power))
}

interface Place {
  facts: Facts
  /** Its fields, when some value here is an object. */
  under: Map<string, Place>
}

/** What the values of a page say of each field, by path. `name` is the field a scalar at the top goes by: its key. */
export class Neighbours {
  private readonly top: Place = { facts: factsFor(''), under: new Map() }
  private places = 1
  /** How many values it learned from. */
  size = 0

  add(value: Json, name = ''): void {
    this.size++
    // At the top every value has its own name (its key).
    this.top.facts.name = name
    this.walk(value, this.top, 0)
  }

  get(path: Path): Facts | undefined {
    let place: Place | undefined = this.top
    for (const step of path) place = place?.under.get(String(step))
    return place?.facts.seen ? place.facts : undefined
  }

  private walk(value: Json, place: Place, depth: number): void {
    learnOne(place.facts, value)
    if (depth >= MAX_DEPTH || !isObject(value)) return
    for (const field of Object.keys(value)) {
      let next = place.under.get(field)
      if (!next) {
        if (this.places >= MAX_FIELDS) continue
        this.places++
        next = { facts: factsFor(field), under: new Map() }
        place.under.set(field, next)
      }
      this.walk(value[field], next, depth + 1)
    }
  }
}

/** The field's few values, the most common first; null when it is not a choice. */
export function choicesOf(facts: Facts | undefined): string[] | null {
  if (!facts || facts.prose || facts.textCount === 0) return null
  // Something else among the texts: not one closed list.
  if (facts.textCount + facts.nulls !== facts.seen) return null
  if (facts.texts.size < MIN_CHOICES || facts.texts.size > MAX_CHOICES) return null
  const found = commonest(facts)
  return found.some((text) => (facts.texts.get(text) ?? 0) < 2) ? null : found
}

/** The texts a field takes, the most common first. */
export const commonest = (facts: Facts): string[] =>
  [...facts.texts].sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : 1)).map(([text]) => text)

const STATE_HUES = new Map<string, Hue>()
for (const [hue, words] of [
  ['green', 'paid done ok active success succeeded completed complete passed healthy online approved enabled open'],
  ['blue', 'shipped running in_progress processing started sent delivered live'],
  ['amber', 'pending waiting queued scheduled draft new paused warning on_hold'],
  ['rose', 'cancelled canceled failed error rejected refunded expired blocked offline down deleted'],
] as const) {
  for (const word of words.split(' ')) STATE_HUES.set(word, hue)
}
/** The colour a status's word suggests. */
export const hueOf = (text: string): Hue | undefined => STATE_HUES.get(text.toLowerCase().replace(/[\s-]+/g, '_'))

/** Each choice with a colour: the one its word suggests, else the next that no other has. */
export function optionsOf(choices: readonly string[]): { value: string; hue: Hue }[] {
  const given = choices.map(hueOf)
  const free = HUES.filter((hue) => !given.includes(hue))
  let next = 0
  return choices.map((value, i) => ({
    value,
    hue: given[i] ?? (free.length ? free[next++ % free.length] : HUES[i % HUES.length]),
  }))
}

/** The average of a numeric field, when enough values have one. */
export function averageOf(facts: Facts | undefined): number | null {
  return facts && facts.numbers.count >= 3 ? facts.numbers.sum / facts.numbers.count : null
}

/**
 * Two decimals for a number of a field whose numbers have two at most, and some
 * two: an amount (189.90). null when the number itself has more, or there is no
 * such field.
 */
export function decimalsFor(value: number, facts: Facts | undefined): number | null {
  return facts && facts.numbers.count >= 2 && facts.numbers.decimals === 2 && decimalsOf(value) <= 2 ? 2 : null
}

/** A number of that field as it is shown: `189.90` among amounts. */
export const amount = (value: number, facts: Facts | undefined): string =>
  decimalsFor(value, facts) === null ? String(value) : fixed(value, 2)

// ── The order of the fields ─────────────────────────────────────────────────

/**
 * The store hands fields in alphabetical order, so a record would begin with
 * `customer` and `gift`. They are shown by what they tell instead: choices,
 * numbers, yes or no, times, texts (an object with a name reads as one), then
 * objects and lists; by name within each.
 */
const CHOICE = 0
const NUMBER = 1
const TOGGLE = 2
const TIME = 3
const TEXT = 4
const NESTED = 5

/** What a value tells on its own. */
function rankOfValue(value: Json, name: string): number {
  if (momentOf(value, name) !== null) return TIME
  if (typeof value === 'number') return NUMBER
  if (typeof value === 'boolean') return TOGGLE
  if (value === null || typeof value === 'string') return TEXT
  return isObject(value) && labelOf(value) !== null ? TEXT : NESTED
}

/** What a field tells across the values that have it; null when they hold only nulls. */
function rankOfFacts(facts: Facts): number | null {
  const rest = facts.seen - facts.nulls
  if (rest === 0) return null
  if (choicesOf(facts)) return CHOICE
  if (facts.numbers.count === rest) return NUMBER
  if (facts.toggles.yes + facts.toggles.no === rest) return TOGGLE
  if (facts.times === rest) return TIME
  if (facts.lists + facts.objects === 0) return TEXT
  return facts.lists === 0 && facts.labelled === rest ? TEXT : NESTED
}

/** Past this many fields an object stays in the store's order: it is read as JSON. */
const MAX_ORDERED = 500

/**
 * The fields of the object at `path` in the order they are shown, the same on a
 * key's page, in a table and on the cards. The ones most of the neighbours have
 * come first; a value of its own says what a field tells when they don't.
 * `named`: the object is inside another, and its name goes first (`customer`,
 * an item of a list).
 */
export function fieldOrder(
  fields: readonly string[],
  neighbours: Neighbours,
  path: Path | null,
  value?: JsonObject,
  named = false,
): string[] {
  if (fields.length > MAX_ORDERED) return [...fields]
  const parent = path && neighbours.get(path)
  const many = parent !== undefined && parent !== null && parent.objects >= 2
  const label =
    named && value ? LABELS.find((field) => has(value, field) && typeof value[field] === 'string') : undefined
  const ranked = fields.map((field) => {
    const facts = path ? neighbours.get([...path, field]) : undefined
    const own = value && has(value, field) ? value[field] : undefined
    const rare = many && (!facts || facts.seen * 2 < (parent?.objects ?? 0))
    const rank =
      field === label ? -1 : ((facts && rankOfFacts(facts)) ?? (own === undefined ? TEXT : rankOfValue(own, field)))
    return { field, rare, rank }
  })
  ranked.sort(
    (a, b) =>
      Number(a.rare) - Number(b.rare) || a.rank - b.rank || (a.field < b.field ? -1 : a.field > b.field ? 1 : 0),
  )
  return ranked.map((one) => one.field)
}

/** Fields gone over at most to put a value in order: one larger keeps the store's. */
const MAX_ARRANGED = 3000

/** The value with every object's fields in the order they are shown. Edits go by path, so nothing else changes. */
export function arranged(value: Json, neighbours: Neighbours): Json {
  let left = MAX_ARRANGED
  const walk = (at: Json, path: Path | null, named: boolean): Json => {
    if (Array.isArray(at)) {
      left -= at.length
      return at.map((item) => walk(item, null, true))
    }
    if (!isObject(at)) return at
    const fields = Object.keys(at)
    left -= fields.length
    const out: JsonObject = {}
    for (const field of left < 0 ? fields : fieldOrder(fields, neighbours, path, at, named)) {
      put(out, field, walk(at[field], path && path.length < MAX_DEPTH ? [...path, field] : null, true))
    }
    return out
  }
  const out = walk(value, [], false)
  return left < 0 ? value : out
}

// ── One value, with what its neighbours taught ──────────────────────────────

/**
 * The hints a ValueView needs to show and edit `value`. `name` is its key, for
 * a scalar at the top. Lists get none inside: their items have no neighbours.
 */
export function hintsFor(value: Json, neighbours: Neighbours, name: string): ValueHint[] {
  const hints: ValueHint[] = []
  const walk = (at: Json, path: string[], field: string) => {
    if (hints.length >= MAX_FIELDS || path.length > MAX_DEPTH) return
    if (isObject(at)) {
      for (const key of Object.keys(at)) walk(at[key], [...path, key], key)
      return
    }
    // A scalar at the top has no field in common with the other keys.
    const hint = hintFor(at, path.length ? neighbours.get(path) : undefined, field)
    if (hint) hints.push({ path, ...hint })
  }
  walk(value, [], name)
  return hints
}

function hintFor(value: Json, facts: Facts | undefined, name: string): Omit<ValueHint, 'path'> | null {
  if (momentOf(value, name) !== null) return { kind: 'time' }
  if (typeof value === 'string' || value === null) {
    const choices = choicesOf(facts)
    if (choices && (value === null || choices.includes(value))) {
      const options: ValueOption[] = optionsOf(choices)
      return { kind: 'choice', options, note: `one of ${choices.length}, from ${count(facts?.seen ?? 0)} keys` }
    }
    // A null is edited as what the others have there, when they agree.
    return value === null ? nullHint(facts) : null
  }
  if (hasUnsafeNumber(value)) return { note: 'rounded, too large to show exactly' }
  if (typeof value !== 'number') return null
  const average = averageOf(facts)
  const decimals = decimalsFor(value, facts)
  const hint: Omit<ValueHint, 'path'> = {}
  if (decimals !== null) hint.decimals = decimals
  if (average !== null) hint.note = `average ${decimals === null ? decimal(average) : fixed(average, decimals)}`
  return Object.keys(hint).length ? hint : null
}

function nullHint(facts: Facts | undefined): Omit<ValueHint, 'path'> | null {
  const rest = facts ? facts.seen - facts.nulls : 0
  if (!facts || rest === 0) return null
  if (facts.times === rest) return { kind: 'time' }
  if (facts.numbers.count === rest) return { kind: 'number' }
  if (facts.textCount === rest) return { kind: 'text' }
  if (facts.toggles.yes + facts.toggles.no === rest) return { kind: 'toggle' }
  return null
}
