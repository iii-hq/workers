import { useCallback, useEffect, useRef } from 'react'

/** As long as a click on Stop can be meant twice. */
const STOP_LANDED_MS = 500

/**
 * For the button that takes Stop's place: a click this soon after a clicked
 * Stop has landed was still meant for Stop, so a second click never resumes or
 * sends what the first one stopped. A Stop by key leaves no pointer over the
 * new button, and a turn that ends by itself was not clicked: neither waits.
 */
export function useStopLanded(running: boolean) {
  const clicked = useRef(false)
  const until = useRef(0)
  useEffect(() => {
    if (running || !clicked.current) return
    clicked.current = false
    until.current = performance.now() + STOP_LANDED_MS
  }, [running])
  return {
    /** Call it when Stop is clicked. */
    stopClicked: useCallback(() => {
      clicked.current = true
    }, []),
    /** Whether a click now was still meant for Stop. */
    isForStop: useCallback(() => performance.now() < until.current, []),
  }
}
