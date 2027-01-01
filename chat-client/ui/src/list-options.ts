/** How the list is shown in this browser, the same in every pane and tab of it. */

import { useSyncExternalStore } from 'react'
import { type Kept, keptOf, turned } from './lists'

const KEY = 'chat-client:list'
const listeners = new Set<() => void>()

export function readKept(text: string | null): Kept {
  try {
    return keptOf(JSON.parse(text ?? 'null'))
  } catch {
    // Nothing of ours.
    return keptOf(null)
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

export const fold = (id: string): void => setListOptions({ folded: turned(listOptions().folded, id) })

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
