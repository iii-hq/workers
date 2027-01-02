import { useCallback, useEffect, useRef } from 'react'

/** As long as a click can still be meant for what stood there before. */
const MEANT_FOR_STOP_MS = 500
/** The composer that shows it is there by then. */
const REFILLED_MS = 1_000

let putBackAt = Number.NEGATIVE_INFINITY

/** Call it right before a Stop puts queued messages back into the box: that
 *  starts a new composer, whose Send stands where Stop was clicked. */
export function stopPutsTextBack() {
  putBackAt = performance.now()
}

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
    if (hasText && now - putBackAt < REFILLED_MS)
      until.current = now + MEANT_FOR_STOP_MS
  }, [])
  return {
    /** Call it when Stop is clicked. */
    stopClicked: useCallback(() => {
      clicked.current = true
    }, []),
    /** Whether a click now, on Resume or on Send, was still meant for Stop. */
    isForStop: useCallback((resumes: boolean) => {
      const now = performance.now()
      return now < until.current || (resumes && now < resumeUntil.current)
    }, []),
  }
}
