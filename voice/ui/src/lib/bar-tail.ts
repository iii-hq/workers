/**
 * The composer's recording bar outlives a finished dictation by a moment.
 * Finish sits where Send is, and the text lands in the message box as the
 * bar goes: a second tap on Finish (or an impatient one while it finishes)
 * would then send the message. Keeping the bar up, inert, a little longer
 * catches that tap. A discarded dictation lands no text and Discard is far
 * from Send, so it gets no tail.
 *
 * The tail is worked out during render, not in an effect: an effect would
 * leave one commit with the status idle and no tail yet, unmounting the bar
 * (its clock, waveform and entry animation) and baring Send for that frame.
 */

import { useEffect, useState } from 'react'
import type { DictationStatus } from './dictation'

/** How long the bar outlives a finished dictation. */
export const BAR_TAIL_MS = 600

interface TailState {
  status: DictationStatus
  tail: boolean
  /** The running dictation is being thrown away. */
  discarded: boolean
}

/** `tail` is true for `BAR_TAIL_MS` after a kept dictation finishes; call `discard` as the person cancels. */
export function useBarTail(status: DictationStatus): { tail: boolean; discard: () => void } {
  const [state, setState] = useState<TailState>({ status, tail: false, discarded: false })
  let { tail } = state
  if (state.status !== status) {
    tail = state.status === 'stopping' && status === 'idle' && !state.discarded
    setState({ status, tail, discarded: status === 'starting' ? false : state.discarded })
  }
  useEffect(() => {
    if (!tail) return undefined
    const timer = window.setTimeout(() => setState((s) => ({ ...s, tail: false })), BAR_TAIL_MS)
    return () => window.clearTimeout(timer)
  }, [tail])
  return { tail, discard: () => setState((s) => ({ ...s, discarded: true })) }
}
