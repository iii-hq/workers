/**
 * The mic control shared by the composer action and the chat-header chip:
 * `useMicPointer` turns pointer events into click-to-toggle and
 * hold-to-talk (pointer held past 400 ms starts, release stops and hands
 * the transcript to `onFinish`; a release within 600 ms of the start is a
 * slow tap and keeps listening), and `MicButton` is the `IconButton` it
 * drives, with the accessible name, the listening state and the inline
 * error tooltip.
 */

import { IconButton } from '@iii-dev/console-ui'
import { copyText } from '@iii-dev/console-ui/format'
import { Mic } from '@iii-workers/icons'
import type React from 'react'
import { useCallback, useEffect, useRef, useState } from 'react'
import type { DictationController } from './dictation'
import { DEFAULT_DICTATION_KEY, type DictationKeyId, dictationKeyLabel } from './dictation-key'
import { useDictation } from './dictation'
import { startOrExplain } from './mic-help'
import { releaseEndsPushToTalk } from './press'
import { type Around, fit } from './fit'
import { type DraftPlace, type PlacedWords, setPressedMic } from './held-place'
import {
  deepActiveElement,
  editableTarget,
  isChatComposer,
  isTouchPointer,
  dictationStartedByTouch,
  releaseComposerFocus,
  setDictationStartedByTouch,
  takeFocusOnTouch,
  typeInto,
} from './focus-target'

const HOLD_THRESHOLD_MS = 400
const MESSAGE_DISPLAY_MS = 4000

/**
 * Start a dictation, or stop the running one and hand its text to
 * `onFinish`. What the mic's click does, for a key or a palette row that
 * has no pointer: the same controller, so the mic's own state follows.
 */
export async function toggleDictation(
  controller: DictationController,
  onFinish: (text: string) => void,
): Promise<void> {
  const status = controller.getState().status
  if (status === 'idle' || status === 'error') {
    setDictationStartedByTouch(false)
    await controller.start()
    return
  }
  if (status === 'listening' || status === 'starting') {
    const text = (await controller.stop()).trim()
    if (text) onFinish(text)
  }
}

/** Whether this browser runs on an Apple platform, for key names. */
export function isApplePlatform(): boolean {
  return typeof navigator !== 'undefined' && /Mac|iPhone|iPad|iPod/.test(navigator.userAgent)
}

/** The one key that dictates, for tooltips: fn on a Mac whose worker hears
    it (see `voice::on-hotkey`), else the chosen dictation key; none when
    the key is off and fn is not heard. */
export function dictationShortcutLabel(fnKey = false, keyId: DictationKeyId = DEFAULT_DICTATION_KEY): string | undefined {
  const mac = isApplePlatform()
  if (mac && fnKey) return 'Hold fn'
  return keyId === 'off' ? undefined : dictationKeyLabel(keyId, mac)
}

export interface MicPointer {
  listening: boolean
  /** The pointer is held down on the mic: push-to-talk, ending on release. */
  holding: boolean
  errorFlash: string | null
  onPointerDown: () => void
  onPointerUp: () => void
  onPointerCancel: () => void
}

export function useMicPointer(controller: DictationController, onFinish: (text: string) => void): MicPointer {
  const { state, stop, cancel } = useDictation(controller)
  const [errorFlash, setErrorFlash] = useState<string | null>(null)
  const [holding, setHolding] = useState(false)
  const holdTimerRef = useRef<number | null>(null)
  const heldRef = useRef(false)
  /** When the held press started this dictation; null when it found one running. */
  const heldStartedAtRef = useRef<number | null>(null)
  const messageTimerRef = useRef<number | null>(null)

  useEffect(() => {
    if (state.status !== 'error' || !state.error) return
    setErrorFlash(state.error)
    if (messageTimerRef.current !== null) window.clearTimeout(messageTimerRef.current)
    messageTimerRef.current = window.setTimeout(() => setErrorFlash(null), MESSAGE_DISPLAY_MS)
  }, [state.status, state.error])

  useEffect(
    () => () => {
      if (holdTimerRef.current !== null) window.clearTimeout(holdTimerRef.current)
      if (messageTimerRef.current !== null) window.clearTimeout(messageTimerRef.current)
    },
    [],
  )

  const listening = state.status === 'listening' || state.status === 'starting'

  const finish = useCallback(async () => {
    const text = (await stop()).trim()
    if (text) onFinish(text)
  }, [stop, onFinish])

  function clearHold() {
    if (holdTimerRef.current !== null) {
      window.clearTimeout(holdTimerRef.current)
      holdTimerRef.current = null
    }
    setHolding(false)
  }

  return {
    listening,
    holding,
    errorFlash,
    onPointerDown() {
      heldRef.current = false
      holdTimerRef.current = window.setTimeout(() => {
        heldRef.current = true
        setHolding(true)
        const status = controller.getState().status
        const starts = status === 'idle' || status === 'error'
        // Only a press that starts dictation can be a slow tap; a long press
        // on a running dictation (the chat-header chip has no bar over the
        // mic) still stops it on release.
        heldStartedAtRef.current = starts ? Date.now() : null
        if (starts) startOrExplain(controller)
      }, HOLD_THRESHOLD_MS)
    },
    onPointerUp() {
      clearHold()
      const status = controller.getState().status
      if (heldRef.current) {
        heldRef.current = false
        const startedAt = heldStartedAtRef.current
        heldStartedAtRef.current = null
        // A slow tap leaves dictation listening; the next tap finishes it.
        if (startedAt !== null && !releaseEndsPushToTalk(Date.now() - startedAt)) return
        if (status === 'listening' || status === 'starting') void finish()
        return
      }
      if (status === 'idle' || status === 'error') startOrExplain(controller)
      else if (status === 'listening' || status === 'starting') void finish()
    },
    onPointerCancel() {
      clearHold()
      if (heldRef.current) {
        heldRef.current = false
        const status = controller.getState().status
        if (status === 'listening' || status === 'starting') {
          setDictationStartedByTouch(false)
          void cancel()
        }
      }
    },
  }
}

export function MicButton({
  pointer,
  className,
  phase,
  level = 0,
  shortcut,
  disabled = false,
}: {
  pointer: MicPointer
  className: string
  /** The controller's status, for the recording, starting and finishing looks; `listening` alone otherwise. */
  phase?: 'idle' | 'starting' | 'listening' | 'stopping' | 'error'
  /** Microphone level 0 to 1; the glow follows it. */
  level?: number
  /** Key label shown in the idle tooltip. */
  shortcut?: string
  /** The running dictation is another box's. */
  disabled?: boolean
}) {
  const { errorFlash } = pointer
  const listening = pointer.listening && !disabled
  const state = phase ?? (listening ? 'listening' : 'idle')
  const classes = [className, listening ? 'listening' : '', `is-${state}`].filter(Boolean).join(' ')
  const idleTip = shortcut ? `Dictate · ${shortcut}` : 'Dictate'
  const listeningTip = shortcut ? `Listening · ${shortcut} or click to stop` : 'Listening · click to stop'
  const tip = errorFlash ?? (state === 'stopping' ? 'Finishing…' : listening ? listeningTip : idleTip)
  return (
    <IconButton
      label="Dictate"
      tooltip={tip}
      title={errorFlash ?? undefined}
      aria-pressed={listening}
      disabled={disabled}
      style={{ '--voice-level': level } as React.CSSProperties}
      className={classes}
      onPointerDown={(event?: React.PointerEvent) => {
        // Remember how a dictation that starts on this press was started.
        if (state === 'idle' || state === 'error') {
          setDictationStartedByTouch(isTouchPointer(event))
          setPressedMic(event?.currentTarget ?? null)
        }
        takeFocusOnTouch(event)
        pointer.onPointerDown()
      }}
      onPointerUp={pointer.onPointerUp}
      onPointerLeave={pointer.onPointerCancel}
      onPointerCancel={pointer.onPointerCancel}
      // Starting swaps the recording bar in under the finger; the click a mobile
      // browser synthesizes after the tap would then land on the composer and
      // open the keyboard. Suppress that ghost click.
      onTouchEnd={(event: React.TouchEvent) => event.preventDefault()}
      onClick={(event: React.MouseEvent) => {
        event.stopPropagation()
        // The keyboard and a screen reader press without a pointer.
        if (event.detail !== 0) return
        if (state === 'idle' || state === 'error') {
          setDictationStartedByTouch(false)
          setPressedMic(event.currentTarget)
        }
        pointer.onPointerDown()
        pointer.onPointerUp()
      }}
      onContextMenu={(event: { preventDefault(): void }) => event.preventDefault()}
    >
      <Mic />
    </IconButton>
  )
}

/**
 * Hand finished dictation over. Like Wispr Flow it is typed into the field
 * you were in (`target`, captured when dictation began; whatever has focus now
 * where nobody looked then, or the field is gone): the IDE's editor or terminal,
 * a search box. In a chat's draft it goes to the `place` marked as dictation
 * began, fitted to the words around it; a console that marks none gets it
 * through `host.chat.compose`. The clipboard is the last resort.
 */
export async function deliverTranscript(
  host: { chat?: { compose?: (draft: { text?: string; sessionId?: string }) => unknown } },
  text: string,
  target?: HTMLElement | null,
  /** Told where the text stands now, for what may still be done with it there. */
  onTyped?: (where: 'field' | 'composer', field: HTMLElement | null) => void,
  /** The chat it is for, and no other one. */
  sessionId?: string,
  /** The place marked for it, which is in one chat's draft already. */
  draft?: {
    place: DraftPlace
    heard: string
    lost?(): void
    /** Told once the words stand in a box, and what was around them. */
    placed?(words: PlacedWords, around: Around): void
  } | null,
): Promise<'field' | 'composer' | 'clipboard' | 'failed'> {
  // This dictation is over: the next one records how it starts.
  const touch = dictationStartedByTouch()
  setDictationStartedByTouch(false)
  if (draft) {
    const around = draft.place.around()
    const { heard, lost, placed } = draft
    if (draft.place.insert(fit(text, around), {
      heard,
      ...(lost ? { lost } : {}),
      ...(placed ? { placed: (words: PlacedWords) => placed(words, around) } : {}),
    })) {
      if (touch) releaseComposerFocus()
      return 'composer'
    }
    // Its chat is gone or did not take them: no other one gets the words.
    return (await copyText(text)) ? 'clipboard' : 'failed'
  }
  // Without a field it is for the message box, also when a search has the focus by now; so it is for a chat that was named.
  const field = target === null || target?.isConnected ? target : sessionId ? null : editableTarget(deepActiveElement())
  if (field && !isChatComposer(field) && typeInto(field, text)) {
    onTyped?.('field', field)
    return 'field'
  }
  if (host.chat?.compose && host.chat.compose({ text: `${text} `, ...(sessionId ? { sessionId } : {}) }) !== 'unavailable') {
    onTyped?.('composer', null)
    if (touch) releaseComposerFocus()
    return 'composer'
  }
  return (await copyText(text)) ? 'clipboard' : 'failed'
}
