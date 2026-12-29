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

type Keys = Partial<Record<Platform, readonly string[]>>
export type OwnKeys = Readonly<Record<string, Keys>>

const PLATFORMS: readonly Platform[] = ['mac', 'other']
const NONE: OwnKeys = {}

/** `undefined`: nothing that could be read, so the default stands. */
function readList(value: unknown): readonly string[] | undefined {
  const wanted = typeof value === 'string' ? [value] : value
  if (!Array.isArray(wanted)) return undefined
  const keys = wanted.filter(
    (key): key is string => typeof key === 'string' && !!parseSequence(key),
  )
  return keys.length === 0 && wanted.length > 0 ? undefined : keys
}

/** One entry as it stands in the file. */
export function readKeys(value: unknown): Keys {
  const perPlatform =
    value && typeof value === 'object' && !Array.isArray(value)
      ? (value as Record<string, unknown>)
      : { mac: value, other: value }
  const keys: Keys = {}
  for (const platform of PLATFORMS) {
    const list = readList(perPlatform[platform])
    if (list) keys[platform] = list
  }
  return keys
}

export function readOwnKeys(value: unknown): OwnKeys {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return NONE
  return Object.fromEntries(
    Object.entries(value).map(([id, keys]) => [id, readKeys(keys)]),
  )
}

/** The section of the file with other keys for one action on one platform;
 *  `null` puts the default back. `undefined`: nothing is left in it. */
export function withKeys(
  section: unknown,
  id: string,
  platform: Platform,
  keys: readonly string[] | null,
): Record<string, unknown> | undefined {
  const all: Record<string, unknown> =
    section && typeof section === 'object' && !Array.isArray(section)
      ? { ...section }
      : {}
  const entry = readKeys(all[id])
  if (keys) entry[platform] = keys
  else delete entry[platform]
  const written = Object.entries(entry).map(([on, list]) => [
    on,
    list?.length === 1 ? list[0] : list,
  ])
  if (written.length > 0) all[id] = Object.fromEntries(written)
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
