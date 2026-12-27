import { useSyncExternalStore } from 'react'

/**
 * A piece of the chat list a browser remembers (pins, archive, order), held
 * once for the page: every list shows it, and a change made after the list
 * that asked for it is gone (an undo) still lands.
 */
export function browserListState<T>(
  key: string,
  load: () => T,
  save: (value: T) => void,
) {
  let value: T | undefined
  const listeners = new Set<() => void>()
  const tell = () => {
    for (const listener of listeners) listener()
  }
  // Another tab changed it. `null` is a cleared store.
  const onStorage = (event: StorageEvent) => {
    if (event.key !== key && event.key !== null) return
    value = load()
    tell()
  }
  const read = (): T => {
    value ??= load()
    return value
  }
  const subscribe = (listener: () => void) => {
    if (listeners.size === 0) {
      // Nobody listened for a while: what is stored is the truth.
      value = load()
      window.addEventListener('storage', onStorage)
    }
    listeners.add(listener)
    return () => {
      listeners.delete(listener)
      if (listeners.size === 0) {
        window.removeEventListener('storage', onStorage)
        value = undefined
      }
    }
  }
  return {
    read,
    update(change: (current: T) => T): void {
      // Nobody listens, so nobody told this page what another tab stored.
      if (listeners.size === 0) value = load()
      const next = change(read())
      if (next === value) return
      value = next
      save(next)
      tell()
    },
    use: (): T => useSyncExternalStore(subscribe, read, read),
  }
}
