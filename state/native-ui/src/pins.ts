/** The keys a person pinned: how they are kept on the device, and the control each value gets. */

import type { JsonObject } from '@iii-dev/native-ui'
import { count, decimal } from './format'
import { isObject, type Json, type Path } from './json'
import { momentOf } from './kinds'

export interface Pin {
  scope: string
  key: string
  /** Ask before turning it on: only when the person marked it so. */
  ask?: boolean
}

/** In one storage value (64 KiB); more than this is a list, not a board. */
export const MAX_PINS = 24

export const samePin = (a: { scope: string; key: string }, b: { scope: string; key: string }): boolean =>
  a.scope === b.scope && a.key === b.key

/** What storage had, read entry by entry. */
export function readPins(stored: unknown): Pin[] {
  if (!Array.isArray(stored)) return []
  const pins: Pin[] = []
  for (const item of stored) {
    if (!isObject(item) || typeof item.scope !== 'string' || typeof item.key !== 'string') continue
    const pin: Pin = { scope: item.scope, key: item.key, ...(item.ask === true ? { ask: true } : {}) }
    if (!pins.some((other) => samePin(other, pin))) pins.push(pin)
  }
  return pins.slice(0, MAX_PINS)
}

export const writePins = (pins: readonly Pin[]): JsonObject[] =>
  pins.map(({ scope, key, ask }) => ({ scope, key, ...(ask ? { ask: true } : {}) }))

/** How a pinned value shows and what can be done to it in place. `path` is where a control writes. */
export type Control =
  | { kind: 'switch'; path: Path; on: boolean; share?: { path: Path; percent: number } }
  | { kind: 'number'; path: Path; text: string; value: number }
  | { kind: 'time'; at: number }
  | { kind: 'text'; text: string }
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

/**
 * A boolean is a switch. An object with one boolean is that switch, with a
 * slider when one number in it is a percentage by its name. A number is a
 * figure; anything else shows as it is.
 */
export function controlOf(value: Json, key: string): Control {
  if (typeof value === 'boolean') return { kind: 'switch', path: [], on: value }
  if (typeof value === 'string') {
    const at = momentOf(value, key)
    return at === null ? { kind: 'text', text: value } : { kind: 'time', at }
  }
  if (typeof value === 'number') {
    const at = momentOf(value, key)
    return at === null ? { kind: 'number', path: [], text: decimal(value), value } : { kind: 'time', at }
  }
  if (!isObject(value)) return { kind: 'value' }
  const fields = Object.keys(value)
  const toggles = fields.filter((field) => typeof value[field] === 'boolean')
  // Two switches: which one is the key's is a guess.
  if (toggles.length !== 1) return { kind: 'value' }
  const shares = fields.filter((field) => isShare(field, value[field]))
  return {
    kind: 'switch',
    path: [toggles[0]],
    on: value[toggles[0]] as boolean,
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
  /** The last step, `+1`; null before anything changed. */
  get delta(): string | null {
    if (this.points.length < 2) return null
    const step = this.points[this.points.length - 1] - this.points[this.points.length - 2]
    if (!Number.isFinite(step) || step === 0) return null
    return step > 0 ? `+${decimal(step)}` : decimal(step)
  }
}

export const pinsFull = `${count(MAX_PINS)} keys are pinned, the most there is room for. Unpin one first.`
