import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { useSyncExternalStore } from 'react'

const TICK_MS = 30_000
const listeners = new Set<() => void>()
let timer: number | undefined

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  timer ??= window.setInterval(() => {
    for (const notify of listeners) notify()
  }, TICK_MS)
  return () => {
    listeners.delete(listener)
    if (listeners.size > 0) return
    window.clearInterval(timer)
    timer = undefined
  }
}

/**
 * A value that depends on the clock or on the date format setting, such as
 * "5m ago". The React Compiler keeps what a component drew until something it
 * was given changes, and neither of those is given: read while drawing, the
 * text would stand still. This draws again when `read` returns something else.
 */
export function useLive<T extends string | number>(read: () => T): T {
  useDateTimeFormat()
  return useSyncExternalStore(subscribe, read, read)
}

/** `useLive` as an element, for lists and callbacks. */
export function LiveText({ read }: { read: () => string }) {
  return useLive(read)
}
