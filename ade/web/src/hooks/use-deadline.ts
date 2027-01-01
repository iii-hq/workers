import { useMemo, useSyncExternalStore } from 'react'

/** The longest a browser timer takes; a later deadline is asked for again. */
const MAX_TIMEOUT_MS = 2 ** 31 - 1

function subscribeTo(deadlineMs: number | null) {
  return (onPassed: () => void) => {
    let timer: ReturnType<typeof setTimeout> | undefined
    const wait = () => {
      if (deadlineMs === null) return
      const left = deadlineMs - Date.now()
      if (left <= 0) return onPassed()
      timer = setTimeout(wait, Math.min(left, MAX_TIMEOUT_MS))
    }
    if (deadlineMs !== null && deadlineMs > Date.now()) wait()
    // A phone that slept has its timers late: look when the page is back.
    document.addEventListener('visibilitychange', onPassed)
    return () => {
      clearTimeout(timer)
      document.removeEventListener('visibilitychange', onPassed)
    }
  }
}

/** True from `deadlineMs` (epoch ms) on, with one re-render when it passes. */
export function useDeadlinePassed(deadlineMs: number | null): boolean {
  const subscribe = useMemo(() => subscribeTo(deadlineMs), [deadlineMs])
  const passed = () => deadlineMs !== null && Date.now() >= deadlineMs
  return useSyncExternalStore(subscribe, passed, passed)
}
