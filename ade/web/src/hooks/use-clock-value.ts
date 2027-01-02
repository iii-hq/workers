import { useSyncExternalStore } from 'react'

const listeners = new Set<() => void>()
let timer: ReturnType<typeof setInterval> | undefined

/** One timer for every value on the page, running while there is one. */
function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  timer ??= setInterval(() => {
    if (document.hidden) return
    for (const notify of listeners) notify()
  }, 1_000)
  return () => {
    listeners.delete(listener)
    if (listeners.size > 0) return
    clearInterval(timer)
    timer = undefined
  }
}

/**
 * What `read` makes of the time, kept current. The clock is read outside of
 * drawing, and the component draws again only when the value changes, so keep
 * the component as small as the words it shows.
 */
export function useClockValue(read: (now: number) => string): string {
  const value = () => read(Date.now())
  return useSyncExternalStore(subscribe, value, value)
}
