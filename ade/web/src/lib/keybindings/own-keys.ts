/**
 * The keys the person chose instead of the defaults: `keybindings` in the
 * ADE's configuration entry, which every browser on this engine shares and
 * which can be edited by hand.
 *
 *   keybindings:
 *     workspace.create: Alt+J            # the same keys everywhere
 *     app.settings: []                   # none at all
 *     chat.approve: { mac: Ctrl+Cmd+Y }  # on a Mac; the default elsewhere
 *
 * The names are the registry's action ids and, for what a page offers while
 * its pane has the keyboard, `<page>.<command>`.
 */

import { useSyncExternalStore } from 'react'
import { type Platform, parseSequence } from './bindings'

type PerPlatform = Partial<Record<Platform, readonly string[]>>
interface Keys extends PerPlatform {
  /** What stands there and can't be read, as it is written. */
  unread?: PerPlatform
}
export type OwnKeys = Readonly<Record<string, Keys>>

const PLATFORMS: readonly Platform[] = ['mac', 'other']
const NONE: OwnKeys = {}

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

const isKeys = (value: unknown): value is string =>
  typeof value === 'string' && !!parseSequence(value)

/** As it is written, for whoever has to find it. */
const written = (value: unknown) =>
  typeof value === 'string' ? value : JSON.stringify(value)

/** An entry with one value for every platform, or one for each. */
const perPlatform = (value: unknown): Record<string, unknown> =>
  isObject(value) ? value : { mac: value, other: value }

/** One entry as it stands in the file. Where nothing in it can be read, the
 *  default stands; what can't be is told in the shortcuts sheet. */
export function readKeys(value: unknown): Keys {
  const entry = perPlatform(value)
  const strangers = Object.entries(entry)
    .filter(([name]) => !PLATFORMS.some((platform) => platform === name))
    .map(([name, keys]) => `${name}: ${written(keys)}`)
  const keys: Keys = {}
  for (const platform of PLATFORMS) {
    const own = entry[platform]
    const wanted = Array.isArray(own) ? own : own == null ? null : [own]
    const read = wanted?.filter(isKeys)
    if (read && (read.length > 0 || wanted?.length === 0)) keys[platform] = read
    const unread = [
      ...(wanted ?? []).filter((one) => !isKeys(one)).map(written),
      ...strangers,
    ]
    if (unread.length > 0) keys.unread = { ...keys.unread, [platform]: unread }
  }
  return keys
}

export function readOwnKeys(value: unknown): OwnKeys {
  if (!isObject(value)) return NONE
  return Object.fromEntries(
    Object.entries(value).map(([id, keys]) => [id, readKeys(keys)]),
  )
}

/** The section of the file with other keys for one action on one platform;
 *  `null` puts the default back. What it says for the other one stays as it is
 *  written. `undefined`: nothing is left in the section. */
export function withKeys(
  section: unknown,
  id: string,
  platform: Platform,
  keys: readonly string[] | null,
): Record<string, unknown> | undefined {
  const all: Record<string, unknown> = isObject(section) ? { ...section } : {}
  const before = perPlatform(all[id])
  const entry: Record<string, unknown> = {}
  for (const on of PLATFORMS)
    if (on !== platform && before[on] != null) entry[on] = before[on]
  if (keys) entry[platform] = keys.length === 1 ? keys[0] : keys
  if (Object.keys(entry).length > 0) all[id] = entry
  else delete all[id]
  return Object.keys(all).length > 0 ? all : undefined
}

let own = NONE
const listeners = new Set<() => void>()

export function setOwnKeys(next: OwnKeys): void {
  if (JSON.stringify(next) === JSON.stringify(own)) return
  own = next
  for (const listener of [...listeners]) listener()
}

/** `undefined`: the default stands. */
export function ownKeysFor(
  id: string,
  platform: Platform,
): readonly string[] | undefined {
  return Object.hasOwn(own, id) ? own[id][platform] : undefined
}

export function subscribeOwnKeys(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** Draw again when a key changes. The keys themselves come from the registry. */
export function useOwnKeys(): OwnKeys {
  return useSyncExternalStore(
    subscribeOwnKeys,
    () => own,
    () => NONE,
  )
}
