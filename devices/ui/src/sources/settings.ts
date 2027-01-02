import type { JsonValue } from '@iii-dev/console-ui'
import type { SourceKind } from '@iii-workers/device-ui'
import { idFrom, secretFor } from './names'

export type Entry = Record<string, JsonValue>

/** Where each kind stands in the settings (devices/src/config.rs). */
export const LISTS: Record<SourceKind, string> = { ssh: 'machines', expo: 'expo', simlock: 'pools' }
/** As T3 lists them. */
export const KINDS: readonly SourceKind[] = ['ssh', 'expo', 'simlock']

export interface Saved {
  kind: SourceKind
  /** Its place in its own list. */
  index: number
  entry: Entry
}

export const entryOf = (value: JsonValue | undefined): Entry =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Entry) : {}
export const textOf = (value: JsonValue | undefined) => (typeof value === 'string' ? value : '')
const listOf = (config: Entry, kind: SourceKind) => {
  const list = config[LISTS[kind]]
  return Array.isArray(list) ? list.map(entryOf) : []
}

/** Every source of the settings, kind by kind. */
export function sourcesOf(value: JsonValue): Saved[] {
  const config = entryOf(value)
  return KINDS.flatMap((kind) => listOf(config, kind).map((entry, index) => ({ kind, index, entry })))
}

/**
 * The settings with `entry` in the place of `before`, or added. `null` when
 * `before` was taken out meanwhile: saving would bring it back.
 */
export function withSource(value: JsonValue, kind: SourceKind, entry: Entry, before: Entry | null): Entry | null {
  const config = entryOf(value)
  const list = listOf(config, kind)
  if (!before) return { ...config, [LISTS[kind]]: [...list, entry] }
  const at = list.findIndex((one) => one.id === before.id)
  if (at < 0) return null
  return { ...config, [LISTS[kind]]: list.map((one, i) => (i === at ? entry : one)) }
}

export function withoutSource(value: JsonValue, { kind, index }: Saved): Entry {
  const config = entryOf(value)
  return { ...config, [LISTS[kind]]: listOf(config, kind).filter((_, i) => i !== index) }
}

/** A new one's first settings. Its id is made from its name once, and stays. */
export function newSource(kind: SourceKind): Entry {
  return kind === 'expo' ? { name: 'Expo Simulators' } : { name: '' }
}

/** Ready to be saved: named, without empty fields, and with an id and a place for its token. */
export function finished(kind: SourceKind, draft: Entry, value: JsonValue): Entry {
  const taken = sourcesOf(value).map(({ entry }) => textOf(entry.id))
  const id = textOf(draft.id) || idFrom(textOf(draft.name), taken)
  const kept = Object.entries(draft)
    .map(([key, one]): [string, JsonValue] => [key, typeof one === 'string' ? one.trim() : one])
    .filter(([, one]) => one !== '')
  const token: Entry = kind === 'ssh' ? {} : { token: `secret://${secretFor(id)}` }
  return { ...token, ...Object.fromEntries(kept), id }
}

const number = (value: JsonValue | undefined, usual: number) => (typeof value === 'number' ? value : usual)
const TARGET = /^[^\s-]\S*$/

/** Why it can't be saved like this, or `null`. The worker checks it once more. */
export function missing(kind: SourceKind, draft: Entry): string | null {
  if (!textOf(draft.name).trim()) return 'Give it a name.'
  if (kind === 'ssh') {
    return TARGET.test(textOf(draft.target).trim()) ? null : 'Enter an SSH alias, or user@host.'
  }
  if (kind === 'simlock') {
    return /^https?:\/\/[^\s/]+/.test(textOf(draft.url).trim())
      ? null
      : 'Enter the address, such as https://simlock.example.com.'
  }
  if (!textOf(draft.project).trim()) return 'Enter the Expo project the sessions run under.'
  if (number(draft.idle_minutes, 10) >= number(draft.max_minutes, 30)) {
    return 'Idle minutes must be smaller than session minutes.'
  }
  const one = number(draft.cents_per_minute, 10) * number(draft.max_minutes, 30)
  return one <= number(draft.max_cents_per_day, 600)
    ? null
    : `One session costs up to ${one} cents: allow at least as much a day, or fewer session minutes.`
}

/** Its line under the name, as in T3: where it is, or what it may take. */
export function describe(kind: SourceKind, entry: Entry): string {
  const many = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`
  if (kind === 'ssh') return textOf(entry.target)
  if (kind === 'expo') {
    const at_once = many(number(entry.max_devices, 2), 'session')
    return `Up to ${at_once} at once, each stopped after ${number(entry.max_minutes, 30)} min or ${number(entry.idle_minutes, 10)} idle min`
  }
  const at_once = many(number(entry.max_devices, 1), 'device')
  return `${textOf(entry.url).replace(/^https?:\/\//, '')} · Up to ${at_once} at once, ${number(entry.max_minutes, 120)} min each`
}
