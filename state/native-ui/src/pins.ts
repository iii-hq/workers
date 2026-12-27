/** The keys a person pinned: how they are kept on the device, and the control each value gets. */

import type { JsonObject } from '@iii-dev/native-ui'
import { clip, count, exact } from './format'
import { isObject, type Json, type Path } from './json'
import { decimalsOf, fieldOrder, type Hue, hueOf, labelOf, momentOf, Neighbours } from './kinds'

export interface Pin {
  scope: string
  key: string
  /** What a widget on Home calls it by: it never changes, and no other pin gets it once this one is gone. */
  n: number
  /** Ask before turning it on: only when the person marked it so. */
  ask?: boolean
}

/** In one storage value (64 KiB); more than this is a list, not a board. */
export const MAX_PINS = 24

export const samePin = (a: { scope: string; key: string }, b: { scope: string; key: string }): boolean =>
  a.scope === b.scope && a.key === b.key

export interface Board {
  /** In the order the person gave them. */
  pins: readonly Pin[]
  /** The highest number ever given. */
  last: number
}

const numberOf = (value: unknown): number =>
  typeof value === 'number' && Number.isSafeInteger(value) && value > 0 ? value : 0

/** What storage had, read entry by entry. A pin without a number, in a bare list too, gets the next one. */
export function readPins(stored: unknown): Board {
  const list = isObject(stored) ? stored.pins : stored
  const items = (Array.isArray(list) ? list : []).filter(isObject)
  let last = Math.max(isObject(stored) ? numberOf(stored.last) : 0, ...items.map((item) => numberOf(item.n)))
  const pins: Pin[] = []
  for (const { scope, key, ask, n } of items) {
    if (typeof scope !== 'string' || typeof key !== 'string' || pins.length >= MAX_PINS) continue
    if (pins.some((other) => samePin(other, { scope, key }))) continue
    const mine = numberOf(n)
    const taken = !mine || pins.some((other) => other.n === mine)
    pins.push({ scope, key, n: taken ? ++last : mine, ...(ask === true ? { ask: true } : {}) })
  }
  return { pins, last }
}

export const writePins = ({ pins, last }: Board): JsonObject => ({
  last,
  pins: pins.map(({ scope, key, n, ask }) => ({ scope, key, n, ...(ask ? { ask: true } : {}) })),
})

/** How a pinned value shows and what can be done to it in place. `path` is where a control writes. */
export type Control =
  | { kind: 'switch'; path: Path; on: boolean; share?: { path: Path; percent: number } }
  | { kind: 'number'; path: Path; text: string; value: number }
  | { kind: 'time'; at: number }
  | { kind: 'text'; text: string }
  /** The sum of an object: its status or first text, a few more of its fields, and when. */
  | { kind: 'record'; title: string; hue: Hue | null; lines: string[]; at: number | null }
  | { kind: 'value' }

const SHARE_WORDS = new Set(['percent', 'percentage', 'pct', 'rollout', 'traffic', 'share'])
const isShare = (name: string, value: Json) =>
  typeof value === 'number' &&
  value >= 0 &&
  value <= 100 &&
  name
    .replace(/([a-z0-9])([A-Z])/g, '$1 $2')
    .toLowerCase()
    .split(/[^a-z]+/)
    .some((word) => SHARE_WORDS.has(word))

/** A boolean of this name says whether the key itself is on. */
export const FLAG_NAMES = new Set(['enabled', 'on', 'active'])

/**
 * The boolean that turns the key on and off: by its name, or because the
 * object holds nothing else besides a percentage. Any other one is a fact
 * about a record (an order's `gift`), and a tap must not change it.
 */
function flagOf(value: JsonObject, shares: readonly string[]): string | null {
  const toggles = Object.keys(value).filter((field) => typeof value[field] === 'boolean')
  const named = toggles.filter((field) => FLAG_NAMES.has(field.toLowerCase()))
  if (named.length === 1) return named[0]
  return toggles.length === 1 && shares.length <= 1 && Object.keys(value).length === 1 + shares.length
    ? toggles[0]
    : null
}

/** A text for one line: a status, a name. */
const isShort = (value: Json): value is string => typeof value === 'string' && /^[^\r\n]{1,60}$/.test(value)

const nobody = new Neighbours()

function recordOf(value: JsonObject): Control {
  // In the order a key's page shows them: a status, figures, then the rest.
  const fields = fieldOrder(Object.keys(value), nobody, [], value)
  const texts = fields.filter((field) => isShort(value[field]) && momentOf(value[field], field) === null)
  const main = texts.find((field) => hueOf(value[field] as string)) ?? texts[0]
  if (main === undefined) return { kind: 'value' }
  const lines: string[] = []
  let at: number | null = null
  for (const field of fields) {
    const one = value[field]
    const moment = momentOf(one, field)
    if (moment !== null) at ??= moment
    else if (field === main || lines.length === 2 || one === null) continue
    else if (typeof one === 'object') {
      const name = isObject(one) ? labelOf(one) : null
      if (name) lines.push(clip(name, 120))
    } else if (typeof one === 'string') {
      if (one) lines.push(clip(one, 120))
    } else lines.push(`${field}: ${typeof one === 'boolean' ? (one ? 'yes' : 'no') : exact(one)}`)
  }
  const title = value[main] as string
  return { kind: 'record', title, hue: hueOf(title) ?? null, lines, at }
}

/** A flag is a switch, with a slider when one number beside it is a percentage by its name. A number is a figure. */
export function controlOf(value: Json, key: string): Control {
  if (typeof value === 'boolean') return { kind: 'switch', path: [], on: value }
  if (typeof value === 'string') {
    const at = momentOf(value, key)
    return at === null ? { kind: 'text', text: value } : { kind: 'time', at }
  }
  if (typeof value === 'number') {
    const at = momentOf(value, key)
    return at === null ? { kind: 'number', path: [], text: exact(value), value } : { kind: 'time', at }
  }
  if (!isObject(value)) return { kind: 'value' }
  const shares = Object.keys(value).filter((field) => isShare(field, value[field]))
  const flag = flagOf(value, shares)
  if (flag === null) return recordOf(value)
  return {
    kind: 'switch',
    path: [flag],
    on: value[flag] as boolean,
    ...(shares.length === 1 ? { share: { path: [shares[0]], percent: value[shares[0]] as number } } : {}),
  }
}

/** A figure's values since the app began to watch, for its little chart. */
export class Series {
  private readonly points: number[]
  constructor(first: number) {
    this.points = [first]
  }
  push(value: number): void {
    this.points.push(value)
    if (this.points.length > 120) this.points.shift()
  }
  /** null with a single point: there is no line to draw. */
  get line(): number[] | null {
    return this.points.length > 1 ? [...this.points] : null
  }
  /**
   * The bottom of the line's own range (a Chart's `min`): the lowest point a
   * tenth of the span over it, a flat line at the top; null with no line. An
   * area's range otherwise begins at 0, and a count of hundreds that moves by
   * ones draws flat.
   */
  get floor(): number | null {
    if (this.points.length < 2) return null
    let lowest = Number.POSITIVE_INFINITY
    let highest = Number.NEGATIVE_INFINITY
    for (const point of this.points) {
      if (point < lowest) lowest = point
      if (point > highest) highest = point
    }
    const span = highest - lowest
    return span > 0 && Number.isFinite(span) ? lowest - span / 10 : lowest - 1
  }
  /** The last step, `+1`; null before anything changed. */
  get delta(): string | null {
    if (this.points.length < 2) return null
    const [was, is] = this.points.slice(-2)
    // As many decimals as the two have: 0.3 - 0.1 is 0.2, not 0.19999999999999998.
    const places = Math.max(decimalsOf(was), decimalsOf(is))
    const step = Number((is - was).toFixed(Math.min(100, places)))
    if (!Number.isFinite(step) || step === 0) return null
    return step > 0 ? `+${exact(step)}` : exact(step)
  }
}

export const pinsFull = `${count(MAX_PINS)} keys are pinned, the most there is room for. Unpin one first.`
