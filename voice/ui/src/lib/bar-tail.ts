/**
 * The composer's recording bar outlives a finished dictation by a moment.
 * Finish sits where Send is, and the text lands in the message box as the
 * bar goes: a second tap on Finish (or an impatient one while it finishes)
 * would then send the message. Keeping the bar up, inert, a little longer
 * catches that tap. A discarded dictation lands no text, so it gets no
 * tail, whichever way it was thrown away (Discard, a key chord, a cancelled
 * hold on the mic).
 *
 * The tail is worked out during render, not in an effect: an effect would
 * leave one commit with the status idle and no tail yet, unmounting the bar
 * (its clock, waveform and entry animation) and baring Send for that frame.
 * `run` counts dictations, so a new one started during a tail gets a fresh
 * bar (its own clock) instead of the last one's.
 */

import { useEffect, useState } from 'react'
import type { DictationStatus } from './dictation'

/** How long the bar outlives a finished dictation. */
export const BAR_TAIL_MS = 600

interface TailState {
  status: DictationStatus
  tail: boolean
  run: number
}

/**
 * `tail` is true for `BAR_TAIL_MS` after a kept dictation ends, including
 * one whose Stop failed but still delivered its committed text (`error`).
 * `discarded` is read as the dictation ends (the controller's `lastEndDiscarded`).
 */
export function useBarTail(status: DictationStatus, discarded: () => boolean): { tail: boolean; run: number } {
  const [state, setState] = useState<TailState>({ status, tail: false, run: 0 })
  let { tail, run } = state
  if (state.status !== status) {
    tail = state.status === 'stopping' && (status === 'idle' || status === 'error') && !discarded()
    if (status === 'starting') run += 1
    setState({ status, tail, run })
  }
  useEffect(() => {
    if (!tail) return undefined
    const timer = window.setTimeout(() => setState((s) => ({ ...s, tail: false })), BAR_TAIL_MS)
    return () => window.clearTimeout(timer)
  }, [tail])
  return { tail, run }
}
