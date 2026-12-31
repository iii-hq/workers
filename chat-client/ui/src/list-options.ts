/** How the list is shown in this browser, the same in every pane and tab of it. */

import { useSyncExternalStore } from 'react'
import type { ListOptions } from './lists'

export interface Kept extends ListOptions {
  /** The parts that are folded, by their ids. */
  folded: readonly string[]
}

const KEY = 'chat-client:list'
const listeners = new Set<() => void>()

export function readKept(text: string | null): Kept {
  let kept: Partial<Record<keyof Kept, unknown>> = {}
  try {
    const value: unknown = JSON.parse(text ?? 'null')
    if (value && typeof value === 'object') kept = value
  } catch {
    // Nothing of ours.
  }
  return {
    show: kept.show === 'unread' ? 'unread' : 'all',
    sort: kept.sort === 'name' ? 'name' : 'recent',
    folded: Array.isArray(kept.folded) ? kept.folded.filter((id) => typeof id === 'string') : [],
  }
}

const stored = () => {
  try {
    return localStorage.getItem(KEY)
  } catch {
    return null
  }
}

let now: Kept | null = null
export const listOptions = (): Kept => {
  now ??= readKept(stored())
  return now
}

const changed = () => {
  for (const listener of listeners) listener()
}

export function setListOptions(change: Partial<Kept>): void {
  now = { ...listOptions(), ...change }
  try {
    localStorage.setItem(KEY, JSON.stringify(now))
  } catch {
    // It holds as long as the page does.
  }
  changed()
}

export function fold(id: string): void {
  const { folded } = listOptions()
  setListOptions({ folded: folded.includes(id) ? folded.filter((other) => other !== id) : [...folded, id] })
}

/** Another tab changed it. */
const heard = (event: StorageEvent) => {
  if (event.key !== KEY) return
  now = readKept(event.newValue)
  changed()
}

const subscribe = (listener: () => void) => {
  if (listeners.size === 0) window.addEventListener('storage', heard)
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
    if (listeners.size === 0) window.removeEventListener('storage', heard)
  }
}

export const useListOptions = (): Kept => useSyncExternalStore(subscribe, listOptions)
