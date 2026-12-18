/**
 * What the composer's toolbar turns into while you dictate: a cross that
 * throws the recording away, one rounded track with a red recording dot,
 * the live waveform and the time spoken so far, then a blue check (the
 * Send button's shape and colour) that stops and puts the text in the
 * message box. The cross sits at the far left, away from the mic: a second
 * tap where the mic was lands on the track, which finishes like the check
 * (what a person tapping the mic again expects), never on Discard. It lies
 * over the toolbar (the console makes the toolbar its containing block)
 * and stays a moment after the dictation is over (see `useBarTail`), so a
 * second tap on the check does not land on Send. While the mic is held
 * down for push-to-talk it lets the pointer through, so lifting the finger
 * still lands on the mic.
 */

import { IconButton } from '@iii-dev/console-ui'
import { Check, X } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import type { DictationController, DictationStatus } from '../lib/dictation'
import { deepActiveElement, dictationStartedByTouch, editableTarget, takeFocusOnTouch } from '../lib/focus-target'
import { formatClock } from '../lib/format'
import { LiveWaveform } from '../lib/live-waveform'

export function RecordingBar({
  controller,
  status,
  holding,
  onDone,
  onCancel,
}: {
  controller: DictationController
  status: DictationStatus
  holding: boolean
  onDone: () => void
  onCancel: () => void
}) {
  const elapsed = useListeningClock(status)
  const doneRef = useRef<HTMLButtonElement>(null)
  const stopping = status === 'stopping'

  // A click on the mic leaves focus on a control now under the bar: carry it to Done.
  // When a finger started it, the composer's editor can still hold focus with the
  // keyboard merely hidden (Android's back key does that); the phone brings
  // the keyboard back over the recording. Done takes focus instead: it keeps
  // the toolbar shown (it lives in the composer) and no keyboard comes up.
  useEffect(() => {
    const active = deepActiveElement()
    if (!(active instanceof HTMLElement)) return
    if (active.closest('.voice-composer-btn') || (dictationStartedByTouch() && editableTarget(active))) {
      doneRef.current?.focus({ preventScroll: true })
    }
  }, [])

  return (
    <div className="voice-recording-bar" data-status={status} data-holding={holding || undefined} role="group" aria-label="Dictation">
      <IconButton
        label="Cancel dictation"
        tooltip="Discard"
        tooltipSide="top"
        className="voice-recording-cancel"
        disabled={stopping}
        onPointerDown={takeFocusOnTouch}
        onClick={onCancel}
      >
        <X />
      </IconButton>
      {/* A pointer convenience: the check below is the keyboard and screen-reader way to finish. */}
      <div
        className="voice-recording-track"
        onClick={() => {
          if (!stopping) onDone()
        }}
      >
        <span className="voice-recording-dot" aria-hidden="true" />
        <LiveWaveform
          className="voice-recording-wave"
          active={status === 'listening'}
          processing={stopping}
          getAnalyser={controller.getAnalyser}
          fadeWidth={32}
        />
        <span className="voice-recording-time" aria-label={`${Math.floor(elapsed)} seconds`}>
          {formatClock(elapsed)}
        </span>
      </div>
      <IconButton
        ref={doneRef}
        label="Finish dictation"
        tooltip={stopping ? 'Finishing' : 'Insert the text'}
        tooltipSide="top"
        className={['voice-recording-done', stopping ? 'is-stopping' : ''].filter(Boolean).join(' ')}
        aria-busy={stopping || undefined}
        onPointerDown={takeFocusOnTouch}
        onClick={() => {
          if (!stopping) onDone()
        }}
      >
        <Check />
      </IconButton>
    </div>
  )
}

/** How long the bar outlives a finished dictation. */
const BAR_TAIL_MS = 600

/**
 * True for a moment after a dictation finishes. The check sits where Send
 * is, and the text lands in the message box as the bar goes: a second tap
 * on the check (or an impatient one while it finishes) would then send the
 * message. Keeping the bar, inert, a little longer catches that tap.
 */
export function useBarTail(status: DictationStatus): boolean {
  const [tail, setTail] = useState(false)
  const previous = useRef(status)
  useEffect(() => {
    const was = previous.current
    previous.current = status
    if (was === 'stopping' && status === 'idle') {
      setTail(true)
      const timer = window.setTimeout(() => setTail(false), BAR_TAIL_MS)
      return () => window.clearTimeout(timer)
    }
    setTail(false)
    return undefined
  }, [status])
  return tail
}

/** Seconds spent listening, held still while the transcript is finished. */
function useListeningClock(status: DictationStatus): number {
  const [elapsed, setElapsed] = useState(0)
  const startedAt = useRef<number | null>(null)
  useEffect(() => {
    if (status !== 'listening') return
    startedAt.current ??= performance.now()
    const tick = () => setElapsed((performance.now() - (startedAt.current ?? 0)) / 1000)
    tick()
    const timer = window.setInterval(tick, 250)
    return () => window.clearInterval(timer)
  }, [status])
  return elapsed
}
