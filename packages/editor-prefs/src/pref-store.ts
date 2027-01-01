/* One localStorage value that every bundle on the page follows. Each worker
   page carries its own copy of this file, so a change travels by event: a
   `storage` event between tabs, a CustomEvent within one. */

import { useSyncExternalStore } from 'react'

/** Storage is absent off the browser and blocked in some privacy modes. */
function storage(): Storage | null {
  try {
    return typeof window === 'undefined' ? null : (window.localStorage ?? null)
  } catch {
    return null
  }
}

export interface PrefStore<T> {
  read(): T
  write(patch: Partial<T>): T
  subscribe(onChange: () => void): () => void
  /** A hook. Not called just `use`: the React Compiler wouldn't know it for one. */
  useValue(): [T, (patch: Partial<T>) => void]
  /** Whether somebody chose this here, be it the default. */
  isSet(field: keyof T): boolean
}

export function createPrefStore<T extends object>({
  key,
  event,
  defaults,
  parse,
}: {
  key: string
  event: string
  defaults: T
  /** Anything unreadable falls back field by field, never as a whole. */
  parse(value: Partial<Record<keyof T, unknown>>): T
}): PrefStore<T> {
  // useSyncExternalStore wants a stable snapshot: re-read only when the raw
  // string changes. `chosen` holds only what somebody chose, so a default
  // can still be told from a choice, and can still change.
  // `text` is what they were read from: `raw`, or what couldn't be stored.
  type Snapshot = { raw: string | null; text: string | null; chosen: Partial<T>; prefs: T }
  let cached: Snapshot = { raw: null, text: null, chosen: {}, prefs: defaults }

  const snapshot = (raw: string | null, text: string | null): Snapshot => {
    try {
      const value = JSON.parse(text || '{}')
      if (value !== null && typeof value === 'object') return { raw, text, chosen: value, prefs: parse(value) }
    } catch {
      // Falls through to the defaults.
    }
    return { raw, text, chosen: {}, prefs: defaults }
  }

  const stored = (): string | null => {
    try {
      return storage()?.getItem(key) ?? null
    } catch {
      return null
    }
  }

  const current = (): Snapshot => {
    const raw = stored()
    // Blocked or full storage: whatever this page set stands until a reload.
    if (cached.raw !== raw) cached = snapshot(raw, raw)
    return cached
  }

  const write = (patch: Partial<T>): T => {
    const prefs = parse({ ...current().chosen, ...patch })
    const fields = Object.keys({ ...current().chosen, ...patch }) as (keyof T)[]
    const text = JSON.stringify(Object.fromEntries(fields.map((field) => [field, prefs[field]])))
    try {
      storage()?.setItem(key, text)
    } catch {
      // Full or blocked: the change still applies until a reload.
    }
    cached = snapshot(stored(), text)
    // Another bundle's copy may not find it in the storage: it goes along.
    if (typeof window !== 'undefined') window.dispatchEvent(new CustomEvent(event, { detail: text }))
    return cached.prefs
  }

  const subscribe = (onChange: () => void): (() => void) => {
    if (typeof window === 'undefined') return () => {}
    const onStorage = (change: StorageEvent) => {
      if (change.key === null || change.key === key) onChange()
    }
    const onEvent = (change: Event) => {
      const { detail } = change as CustomEvent<unknown>
      // Also when it is what the storage has: this copy may hold a later one
      // that couldn't be stored.
      if (typeof detail === 'string' && detail !== cached.text) cached = snapshot(stored(), detail)
      onChange()
    }
    window.addEventListener('storage', onStorage)
    window.addEventListener(event, onEvent)
    return () => {
      window.removeEventListener('storage', onStorage)
      window.removeEventListener(event, onEvent)
    }
  }

  const read = (): T => current().prefs
  const update = (patch: Partial<T>): void => void write(patch)
  return {
    read,
    write,
    subscribe,
    useValue: () => [
      useSyncExternalStore(subscribe, read, () => defaults),
      update,
    ],
    isSet: (field) => field in current().chosen,
  }
}
