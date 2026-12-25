import { useCallback, useEffect, useRef } from 'react'

/** As long as a click can still be meant for what stood there before. */
const MEANT_FOR_STOP_MS = 500
/** Within this time after a clicked Stop, text that comes with a new composer
 *  is what the Stop took out of the queue. */
const PULLED_BACK_MS = 10_000

/** Across composers: putting the queued text back starts a new one. */
let stopClickedAt = Number.NEGATIVE_INFINITY

/**
 * For the button that takes Stop's place: a click right after it changed was
 * still meant for Stop, so it never resumes or sends what was just stopped.
 * The time starts when the button gets its new use, not at the click on Stop:
 * Resume comes only once the server has answered, which can take seconds.
 */
export function useStopLanded({
  running,
  resumable,
  hasText,
}: {
  running: boolean
  /** The harness offers to go on, whether or not something is written. */
  resumable: boolean
  hasText: boolean
}) {
  const clicked = useRef(false)
  const until = useRef(0)
  const resumeUntil = useRef(0)
  useEffect(() => {
    if (running || !clicked.current) return
    clicked.current = false
    until.current = performance.now() + MEANT_FOR_STOP_MS
  }, [running])
  // Also after a turn that ended by itself: the click on Stop came too late.
  // Not for Send: what was written meanwhile goes out at once.
  useEffect(() => {
    if (resumable) resumeUntil.current = performance.now() + MEANT_FOR_STOP_MS
  }, [resumable])
  // biome-ignore lint/correctness/useExhaustiveDependencies: only what the composer starts with
  useEffect(() => {
    const now = performance.now()
    if (hasText && now - stopClickedAt < PULLED_BACK_MS)
      until.current = now + MEANT_FOR_STOP_MS
  }, [])
  return {
    /** Call it when Stop is clicked. */
    stopClicked: useCallback(() => {
      clicked.current = true
      stopClickedAt = performance.now()
    }, []),
    /** Whether a click now, on Resume or on Send, was still meant for Stop. */
    isForStop: useCallback((resumes: boolean) => {
      const now = performance.now()
      return now < until.current || (resumes && now < resumeUntil.current)
    }, []),
  }
}
