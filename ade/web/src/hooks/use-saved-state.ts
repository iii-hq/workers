import { type SetStateAction, useSyncExternalStore } from 'react'

/** How a value is kept in localStorage. */
interface Saved<T> {
  key: string
  /** `raw` is null when nothing is stored, or nothing can be read. */
  parse: (raw: string | null) => T
  /** null removes it. */
  format: (value: T) => string | null
}

/** One value kept in this browser, for everything that shows it. */
export interface SavedState<T> {
  get: () => T
  set: (next: SetStateAction<T>) => void
  subscribe: (listener: () => void) => () => void
}

function read(key: string): string | null {
  try {
    return window.localStorage.getItem(key)
  } catch {
    return null
  }
}

/**
 * Make one per key, outside any component. A change starts from what is stored
 * now and is written at once, so a list that was out of sight, or another tab,
 * never has its change undone by an older copy.
 */
export function savedState<T>({ key, parse, format }: Saved<T>): SavedState<T> {
  const listeners = new Set<() => void>()
  let known: { raw: string | null; value: T } | null = null

  function get(): T {
    const raw = read(key)
    if (known?.raw !== raw || known === null) known = { raw, value: parse(raw) }
    return known.value
  }

  function onStorage(event: StorageEvent): void {
    if (event.key === key || event.key === null)
      for (const listener of listeners) listener()
  }

  return {
    get,
    set(next) {
      const before = get()
      const value =
        typeof next === 'function' ? (next as (now: T) => T)(before) : next
      if (value === before) return
      try {
        const raw = format(value)
        if (raw === null) window.localStorage.removeItem(key)
        else window.localStorage.setItem(key, raw)
      } catch {
        /* Private mode or a full store: it lasts as long as the page. */
      }
      known = { raw: read(key), value }
      for (const listener of listeners) listener()
    },
    subscribe(listener) {
      if (listeners.size === 0) window.addEventListener('storage', onStorage)
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
        if (listeners.size === 0)
          window.removeEventListener('storage', onStorage)
      }
    },
  }
}

/** The value, and its setter, which never changes. */
export function useSavedState<T>({
  get,
  set,
  subscribe,
}: SavedState<T>): [T, SavedState<T>['set']] {
  return [useSyncExternalStore(subscribe, get, get), set]
}
