/**
 * The `voice-dictate` composer action: the mic beside the attach button.
 * Click toggles listening and holding past 400 ms is push-to-talk; the
 * console's Dictate command (Ctrl+Shift+D on a Mac, Alt+Shift+D elsewhere)
 * does the same from the keyboard: tap to start and tap to stop, or hold
 * the chord and talk, and the text lands when you let go. Holding fn or the
 * dictation key (right Option unless changed on the Voice page) works
 * anywhere, not just here (see `../keys`). While it
 * listens the toolbar becomes the `RecordingBar`: a live waveform, the time,
 * cancel and done. The transcript, cleaned up, goes where the person was
 * typing, else to the composer through `host.chat.compose`. Consoles
 * without the toolbar slot never call this; the chip and the live row carry
 * the mic there.
 */

import type { Host } from '@iii-dev/console-ui'
import { useEffect, useRef, useState } from 'react'
import { doctor } from '../lib/client'
import { createCommandHold } from '../lib/command-hold'
import type { DictationController } from '../lib/dictation'
import { useDictation, useDictationLevel } from '../lib/dictation'
import { useBarTail } from '../lib/bar-tail'
import { useDictationKey } from '../lib/dictation-key-setting'
import { setDictationStartedByTouch } from '../lib/focus-target'
import { dictationShortcutLabel, MicButton, toggleDictation, useMicPointer } from '../lib/mic'
import { DictationNotice, MicHelp } from '../lib/mic-help'
import { type DictationKeys, useFnAvailable } from '../keys'
import type { Ready } from '../lib/ready'
import type { ComposerActionProps, ComposerActionRegistration } from '../lib/types'
import { RecordingBar } from './RecordingBar'

/** Key auto-repeat re-fires the command while the chord is held; calls this close together are one press. */
const KEY_REPEAT_MS = 700

export function createVoiceComposerAction(
  host: Host,
  controller: DictationController,
  keys: DictationKeys,
  ready: Ready,
): ComposerActionRegistration {
  const finish = (text: string) => void keys.finish(text)
  let lastRunAt = 0
  const hold = createCommandHold()

  const onCommand = () => {
    const now = Date.now()
    const repeat = now - lastRunAt < KEY_REPEAT_MS
    lastRunAt = now
    if (repeat) return
    const status = controller.getState().status
    if (status === 'idle' || status === 'error') hold.started()
    else hold.ended()
    keys.captureTarget()
    void toggleDictation(controller, finish)
  }

  const onKeyDown = (event: KeyboardEvent) => hold.keydown(event)
  /** Releasing a chord held past the threshold stops and delivers, like lifting a finger off the mic. */
  const onKeyUp = (event: KeyboardEvent) => {
    if (!hold.keyup(event) || !controller.listening) return
    lastRunAt = Date.now()
    void toggleDictation(controller, finish)
  }

  function VoiceComposerAction({ sessionId, isStreaming, sending }: ComposerActionProps) {
    const here = useRef<HTMLSpanElement>(null)
    const [isMine, setIsMine] = useState(false)
    const [available, setAvailable] = useState(false)
    const pointer = useMicPointer(controller, finish)
    const { state } = useDictation(controller)
    const level = useDictationLevel(controller)
    const { tail, run } = useBarTail(state.status, controller.lastEndDiscarded)

    const fnReady = useFnAvailable(keys)
    const [dictationKey] = useDictationKey()

    useEffect(() => {
      let cancelled = false
      doctor(host.iii)
        .then(() => {
          if (!cancelled) setAvailable(true)
        })
        .catch(() => {
          if (!cancelled) setAvailable(false)
        })
      return () => {
        cancelled = true
      }
    }, [])

    useEffect(() => {
      // Of its own for each message box: the first one that closes would take shared ones away from the others.
      const down = (event: KeyboardEvent) => onKeyDown(event)
      const up = (event: KeyboardEvent) => onKeyUp(event)
      const reset = () => hold.reset()
      window.addEventListener('keydown', down, true)
      window.addEventListener('keyup', up, true)
      window.addEventListener('blur', reset)
      return () => {
        window.removeEventListener('keydown', down, true)
        window.removeEventListener('keyup', up, true)
        window.removeEventListener('blur', reset)
      }
    }, [])

    const active = state.status === 'starting' || state.status === 'listening' || state.status === 'stopping'
    // Every open chat shows the recording. Its words can go along with a message of this one,
    // unless they are for another chat, or for a field outside, such as the IDE's editor.
    const goHere = () => {
      const to = keys.destination()
      return to === null ? keys.isIn(sessionId) : here.current?.closest('[data-chat-session-id]')?.contains(to) === true
    }
    useEffect(() => { setIsMine(active && goHere()) }, [active])

    // Sent by the button here, by Enter or by the console's own Send: the words that are still said go along.
    useEffect(() => {
      if (!active || !sending) return
      return sending.finishFirst(async () => {
        if (!goHere()) return true
        // Finished already: whoever did puts the words into the draft.
        if (controller.getState().status === 'stopping') return controller.bringsText()
        const text = (await controller.stop()).trim()
        return text !== '' && keys.finish(text, sessionId ?? undefined)
      })
    }, [active, sending, sessionId])

    if (!available) return null

    const className = ['voice-composer-action', isStreaming ? 'streaming' : ''].filter(Boolean).join(' ')
    // The bar lingers, finishing and inert, a moment after the text lands (see `useBarTail`).
    const running = active || tail
    // What is said into another box is shown there: this one doesn't listen.
    const elsewhere = running && keys.forField()
    const recording = running && !elsewhere
    return (
      <span
        ref={here}
        className={className}
        data-status={elsewhere ? 'idle' : state.status}
        data-recording={recording || undefined}
        onPointerEnter={ready.soon}
        onFocus={ready.soon}
      >
        {recording ? (
          <RecordingBar
            key={run}
            controller={controller}
            status={active ? state.status : 'stopping'}
            holding={pointer.holding}
            onDone={() => void toggleDictation(controller, finish)}
            onSend={sending && isMine ? sending.send : undefined}
            onCancel={() => {
              setDictationStartedByTouch(false)
              void controller.cancel()
            }}
          />
        ) : null}
        {/* A console without overlays has nowhere else to say it. */}
        {host.overlays ? null : <><MicHelp host={host} controller={controller} /><DictationNotice controller={controller} onText={finish} onInsert={keys.insertHeard} /></>}
        <MicButton pointer={pointer} className="voice-composer-btn" disabled={elsewhere} phase={elsewhere ? 'idle' : state.status} level={elsewhere ? 0 : level} shortcut={dictationShortcutLabel(fnReady, dictationKey)} />
      </span>
    )
  }

  return {
    id: 'voice-dictate',
    render: VoiceComposerAction,
    command: {
      title: 'Dictate',
      detail:
        'Hold fn (or the dictation key, Right Alt unless changed on the Voice page) and talk; let go and the text is typed where your cursor is, or into the message box. A tap starts and stops',
      keywords: ['voice', 'mic', 'microphone', 'speech', 'record', 'talk'],
      shortcut: { mac: ['Ctrl+Shift+D'], other: ['Alt+Shift+D'] },
      firesWhileTyping: true,
      run: onCommand,
    },
  }
}
