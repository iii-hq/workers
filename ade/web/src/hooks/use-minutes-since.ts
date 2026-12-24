import { useSyncExternalStore } from 'react'
import { shortAge } from '@/lib/short-age'

/** How late a label can turn over to its next minute. */
const TICK_MS = 5_000

const listeners = new Set<() => void>()
let timer: ReturnType<typeof setInterval> | undefined

/** One timer for every label on the page, running while there is one. */
function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  timer ??= setInterval(() => {
    for (const notify of listeners) notify()
  }, TICK_MS)
  return () => {
    listeners.delete(listener)
    if (listeners.size > 0) return
    clearInterval(timer)
    timer = undefined
  }
}

const never = () => () => {}

/**
 * How long ago `since` was (`3m`, `2h`), or nothing in its first minute. The
 * component that calls it renders again only when those words change, so keep
 * it as small as the words.
 */
export function useMinutesSince(since: number | undefined): string {
  const read = () => {
    if (since === undefined) return ''
    const now = Date.now()
    return now - since < 60_000 ? '' : shortAge(since, now)
  }
  return useSyncExternalStore(
    since === undefined ? never : subscribe,
    read,
    read,
  )
}

/** An age that moves on while it is on screen (`now`, `5m`, `2h`). */
export function useShortAge(at: number): string {
  const read = () => shortAge(at, Date.now())
  return useSyncExternalStore(subscribe, read, read)
}
