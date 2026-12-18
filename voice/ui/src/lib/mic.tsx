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
import { MIC_DENIED, MIC_INSECURE, micUnavailableReason } from './capture'
import type { DictationController } from './dictation'
import { DEFAULT_DICTATION_KEY, type DictationKeyId, dictationKeyLabel } from './dictation-key'
import { useDictation } from './dictation'
import { MicHelpDialog, type MicHelpKind } from './mic-help'
import { releaseEndsPushToTalk } from './press'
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
  /** The microphone cannot open and the person can fix it: the help to show. */
  help: MicHelpKind | null
  dismissHelp: () => void
  /** Ask for the microphone again, from the help's own button. */
  retry: () => void
  onPointerDown: () => void
  onPointerUp: () => void
  onPointerCancel: () => void
}

export function useMicPointer(controller: DictationController, onFinish: (text: string) => void): MicPointer {
  const { state, start, stop, cancel } = useDictation(controller)
  const [errorFlash, setErrorFlash] = useState<string | null>(null)
  const [help, setHelp] = useState<MicHelpKind | null>(null)
  const [holding, setHolding] = useState(false)
  const holdTimerRef = useRef<number | null>(null)
  const heldRef = useRef(false)
  /** When the held press started this dictation; null when it found one running. */
  const heldStartedAtRef = useRef<number | null>(null)
  const messageTimerRef = useRef<number | null>(null)

  useEffect(() => {
    if (state.status !== 'error' || !state.error) return
    // A refused or unreachable microphone needs the person's hand: say how,
    // in a dialog that stays until they close it (a tooltip never shows on
    // a phone, and a flash is gone before the steps are read).
    if (state.error === MIC_DENIED) setHelp('denied')
    else if (state.error === MIC_INSECURE) setHelp('insecure')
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

  /** Start, unless this page can never reach the microphone: then explain. */
  function startOrExplain() {
    if (micUnavailableReason()) {
      setHelp('insecure')
      return
    }
    void start()
  }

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
    help,
    dismissHelp: () => setHelp(null),
    retry() {
      setHelp(null)
      startOrExplain()
    },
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
        if (starts) startOrExplain()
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
      if (status === 'idle' || status === 'error') startOrExplain()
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
}: {
  pointer: MicPointer
  className: string
  /** The controller's status, for the recording, starting and finishing looks; `listening` alone otherwise. */
  phase?: 'idle' | 'starting' | 'listening' | 'stopping' | 'error'
  /** Microphone level 0 to 1; the glow follows it. */
  level?: number
  /** Key label shown in the idle tooltip. */
  shortcut?: string
}) {
  const { listening, errorFlash } = pointer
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
      style={{ '--voice-level': level } as React.CSSProperties}
      className={classes}
      onPointerDown={(event?: React.PointerEvent) => {
        // Remember how a dictation that starts on this press was started.
        if (state === 'idle' || state === 'error') setDictationStartedByTouch(isTouchPointer(event))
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
      onClick={(event: React.MouseEvent) => event.stopPropagation()}
      onContextMenu={(event: { preventDefault(): void }) => event.preventDefault()}
    >
      <Mic />
    </IconButton>
  )
}

/** The mic's help dialog; render it beside the `MicButton` it belongs to. */
export function MicHelp({ pointer }: { pointer: MicPointer }) {
  return <MicHelpDialog kind={pointer.help} onClose={pointer.dismissHelp} onRetry={pointer.retry} />
}

/** Hand dictated text to the composer, or the clipboard when no composer slot exists. */
/**
 * Hand finished dictation over. Like Wispr Flow it is typed into the field
 * you were in (`target`, captured when dictation began, else whatever has
 * focus now): the IDE's editor or terminal, a search box. The chat composer,
 * or no field at all, goes through `host.chat.compose`; the clipboard is the
 * last resort.
 */
export async function deliverTranscript(
  host: { chat?: { compose?: (draft: { text?: string }) => void } },
  text: string,
  target?: HTMLElement | null,
): Promise<'field' | 'composer' | 'clipboard' | 'failed'> {
  // This dictation is over: the next one records how it starts.
  const touch = dictationStartedByTouch()
  setDictationStartedByTouch(false)
  const field = target?.isConnected ? target : editableTarget(deepActiveElement())
  if (field && !isChatComposer(field) && typeInto(field, text)) return 'field'
  if (host.chat?.compose) {
    host.chat.compose({ text: `${text} ` })
    if (touch) releaseComposerFocus()
    return 'composer'
  }
  return (await copyText(text)) ? 'clipboard' : 'failed'
}
