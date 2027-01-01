/**
 * What the composer's toolbar turns into while you dictate: a cross that
 * throws the recording away, one rounded track with a red recording dot,
 * the live waveform and the time spoken so far, then a blue check (the
 * Send button's shape and colour) that stops and puts the text in the
 * message box. Where the console lends its Send, that stands beside it: one
 * press stops, writes and sends. The cross sits at the far left, away from the mic: a second
 * tap where the mic was lands on the track, which finishes like the check
 * (what a person tapping the mic again expects), never on Discard. It lies
 * over the toolbar (the console makes the toolbar its containing block)
 * and stays a moment after the dictation is over (see `../lib/bar-tail`), so a
 * second tap on the check does not land on Send. While the mic is held
 * down for push-to-talk it lets the pointer through, so lifting the finger
 * still lands on the mic.
 */

import { IconButton } from '@iii-dev/console-ui'
import { ArrowUp, Check, X } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import { type DictationController, type DictationStatus, useDictation } from '../lib/dictation'
import { deepActiveElement, dictationStartedByTouch, editableTarget, isTouchPointer, takeFocusOnTouch } from '../lib/focus-target'
import { formatClock } from '../lib/format'
import { LiveWaveform } from '../lib/live-waveform'

export function RecordingBar({
  controller,
  status,
  holding,
  onDone,
  onSend,
  onCancel,
}: {
  controller: DictationController
  status: DictationStatus
  holding: boolean
  onDone: () => void
  /** Finish, and send the message with the words in it. */
  onSend?: () => void
  onCancel: () => void
}) {
  const elapsed = useListeningClock(status)
  const { state: { silence } } = useDictation(controller)
  const doneRef = useRef<HTMLButtonElement>(null)
  const stopping = status === 'stopping'
  /** Send was pressed: it is what waits for the words, not Finish. */
  const [sent, setSent] = useState(false)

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
    // The caret, or the button a finger pressed, keeps the focus. The row around it cancels every
    // press for that, which costs a tap its click in WebKit: a finger's press stays in here.
    <div className="voice-recording-bar" data-status={status} data-holding={holding || undefined} role="group" aria-label="Dictation"
      onPointerDown={(event) => { if (isTouchPointer(event)) event.stopPropagation() }}
      onMouseDown={(event) => event.preventDefault()}>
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
      {/* biome-ignore lint/a11y/useKeyWithClickEvents lint/a11y/noStaticElementInteractions: a pointer convenience; the Finish check below is the keyboard and screen-reader way to finish */}
      <div
        className="voice-recording-track"
        onClick={() => {
          if (!stopping) onDone()
        }}
      >
        <span className="voice-recording-dot" aria-hidden="true" />
        {silence && !stopping ? <span className="voice-recording-silence" role="alert">{silence}</span> : (
          <LiveWaveform
            className="voice-recording-wave"
            active={status === 'listening'}
            processing={stopping}
            getAnalyser={controller.getAnalyser}
            fadeWidth={32}
          />
        )}
        <span className="voice-recording-time" aria-label={`${Math.floor(elapsed)} seconds`}>
          {formatClock(elapsed)}
        </span>
      </div>
      <IconButton
        ref={doneRef}
        label="Finish dictation"
        tooltip={stopping ? 'Finishing' : 'Insert the text'}
        tooltipSide="top"
        className={['voice-recording-done', onSend || sent ? 'is-quiet' : '', stopping && !sent ? 'is-stopping' : ''].filter(Boolean).join(' ')}
        aria-busy={(stopping && !sent) || undefined}
        onPointerDown={takeFocusOnTouch}
        onClick={() => {
          if (!stopping) onDone()
        }}
      >
        <Check />
      </IconButton>
      {onSend || sent ? (
        <IconButton
          label="Send with what you said"
          tooltip={stopping ? 'Finishing' : 'Finish and send'}
          tooltipSide="top"
          className={['voice-recording-done', stopping ? (sent ? 'is-stopping' : 'is-quiet') : ''].filter(Boolean).join(' ')}
          aria-busy={(stopping && sent) || undefined}
          onPointerDown={takeFocusOnTouch}
          onClick={() => {
            if (stopping || !onSend) return
            setSent(true)
            onSend()
          }}
        >
          <ArrowUp />
        </IconButton>
      ) : null}
    </div>
  )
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
