/**
 * Dictation from the keyboard, anywhere in the console, the way Wispr Flow
 * works: hold fn (or the dictation key, the right Option key unless chosen
 * otherwise on the Voice page), talk, let go, and the words are
 * typed where your cursor is — the IDE's editor or terminal, a search box —
 * or into the chat composer when no field has focus. A quick tap starts
 * hands-free dictation and a second tap finishes it.
 *
 * Installed once by `setup`, so it works whatever is on screen, chat or
 * not. fn is heard by the worker (`voice::on-hotkey`; browsers never see a bare
 * fn), the dictation key by the page. While a dictation runs and nothing else
 * on screen shows it, a small pill at the bottom of the window does, with its
 * own Finish and Discard: an open microphone is never out of sight.
 *
 * Escape throws the running dictation away (`../lib/escape`).
 */

import type { Host } from '@iii-dev/console-ui'
import { copyText } from '@iii-dev/console-ui/format'
import { Check, X } from '@iii-workers/icons'
import { useEffect, useState, useSyncExternalStore } from 'react'
import { createRoot } from 'react-dom/client'
import { doctor } from '../lib/client'
import type { AsSaid, Said } from '../lib/as-said'
import { type DictationController, useDictation } from '../lib/dictation'
import { createEscape, onlyHintOpen } from '../lib/escape'
import { createDictationKeyGesture, createHoldGesture } from '../lib/dictation-key'
import { readDictationKey } from '../lib/dictation-key-setting'
import { deepActiveElement, dictationStartedByTouch, editableTarget, isChatComposer, setDictationStartedByTouch } from '../lib/focus-target'
import { fit } from '../lib/fit'
import { followDictation, isWrittenAgain, type PlaceCapableChat, setPressedMic } from '../lib/held-place'
import { type Destination, KeptPlaces } from '../lib/kept-places'
import { LiveWaveform } from '../lib/live-waveform'
import { deliverTranscript, toggleDictation } from '../lib/mic'

/** fn held this long is push-to-talk: short enough to feel instant, long
    enough that fn+arrow or fn+delete never opens the mic. */
const FN_HOLD_MS = 180
const HOTKEY_FN = 'iii::voice-ui::hotkey'
/** Voice's own dictation controls: a press on them is not a modifier click. */
const VOICE_CONTROLS = '.voice-composer-action, .voice-field-mic, .voice-recording-bar, .voice-chip-root, .voice-pill, .voice-hero'

interface HotkeyEvent {
  key: string
  action: 'down' | 'up' | 'chord'
}

export interface DictationKeys {
  /** Remember `field`, else the focused one, as a key, a command or that field's mic starts dictation; `null` forgets it. */
  captureTarget(field?: HTMLElement | null): void
  /**
   * Deliver finished text to the remembered field, else the composer; with
   * `sessionId`, to that chat's composer and no other. Whether a composer has
   * it; when no place took it, it is in the clipboard and the person is told.
   */
  finish(text: string, sessionId?: string): Promise<boolean>
  /** Put what was heard of the newest failed dictation where that one was meant to go. */
  insertHeard(): void
  /** The remembered field of the running dictation; null when its words go to a composer. */
  destination(): HTMLElement | null
  /** Whether those words are for that chat's composer, and not for another one that is open. */
  isIn(sessionId: string | null | undefined): boolean
  /** Whether the words of the running dictation, or of the last one, are for a field and not for a message box. */
  forField(): boolean
  /** Whether the worker hears fn (for tooltips). */
  fnAvailable(): boolean
  subscribeFn(listener: () => void): () => void
}

export function installDictationKeys(host: Host, controller: DictationController, asSaid: AsSaid): DictationKeys & { dispose(): void } {
  /** The field that had focus when the running dictation began. */
  let target: HTMLElement | null = null
  /** `target` is the next dictation's: whoever starts one without a field has none from the last. */
  let captured = false
  let forField = false
  /** The running dictation came from a key: the pill may show it. */
  let fromKey = false
  let fnReady = false
  const fnListeners = new Set<() => void>()

  const isIdle = () => {
    const status = controller.getState().status
    return status === 'idle' || status === 'error'
  }
  const isListening = () => {
    const status = controller.getState().status
    return status === 'listening' || status === 'starting'
  }

  /** Where somebody types, unless that is a message box: the words come to those by themselves. */
  const fieldInFocus = () => {
    const field = editableTarget(deepActiveElement())
    return field && !isChatComposer(field) ? field : null
  }
  const captureTarget = (field?: HTMLElement | null) => {
    if (!isIdle()) return
    target = field === undefined ? fieldInFocus() : field
    captured = field !== null
    // A mic that was let go beside it is not the one that starts this.
    setPressedMic(null)
  }
  /** What the running dictation has for its own, for whoever has its words. */
  const takeOwn = (): Destination => {
    const own = { target, place: held.take() }
    target = null
    return own
  }
  const finish = (text: string, sessionId?: string) => deliver(text, takeOwn(), controller.lastSaid(), sessionId)
  const insertHeard = () => {
    const { unwritten } = controller.getState()
    if (!unwritten) return
    const own = keptPlaces.take() ?? { target: null, place: null }
    controller.dismissUnwritten()
    const text = unwritten.heard.trim()
    if (!text) {
      own.place?.release()
      return
    }
    // Another one may run: how that one was started stays known.
    const touch = dictationStartedByTouch()
    void deliver(text, own, null)
    if (!isIdle()) setDictationStartedByTouch(touch)
  }
  const deliver = async (
    text: string,
    { target: field, place }: Destination,
    said: Said | null,
    sessionId?: string,
  ): Promise<boolean> => {
    const tell = (copied: boolean) => {
      const why = place ? 'The text did not reach the chat you dictated in.' : 'The chat you dictated in is closed.'
      controller.tell(copied ? `${why} It is in your clipboard.` : `${why} You said: ${text}`)
    }
    const delivered = await deliverTranscript(
      host,
      text,
      field,
      (where, typedInto) => {
        if (said) asSaid.begin(said, where, typedInto)
      },
      sessionId,
      place && {
        place,
        heard: said?.raw ?? text,
        lost: () => void copyText(text).then(tell),
        ...(said
          ? {
              placed: (words, around) =>
                asSaid.beginPlaced({ text: fit(said.text, around), raw: fit(said.raw, around) }, words),
            }
          : {}),
      },
    )
    if (delivered === 'clipboard' || delivered === 'failed') tell(delivered === 'clipboard')
    return delivered === 'composer'
  }
  const keyToggle = () => {
    if (isIdle()) {
      captureTarget()
      fromKey = true
    }
    void toggleDictation(controller, (text) => void finish(text))
  }

  /** The hold (fn or the dictation key) that started the running dictation: only it may throw it away. */
  let heldBy: 'key' | 'fn' | null = null
  const holdActions = (owner: 'key' | 'fn') => ({
    toggle: keyToggle,
    holdStart: () => {
      if (!isIdle()) return
      heldBy = owner
      keyToggle()
    },
    holdEnd: () => {
      const owned = heldBy === owner
      if (owned) heldBy = null
      // Releasing a hold finishes a dictation a key started (this hold, or a
      // tap before it), never one the mic or the Voice page started: that one
      // keeps its own way of finishing and its own destination.
      if ((owned || fromKey) && isListening()) keyToggle()
    },
    holdCancel: () => {
      // A recording this hold found running (the mic, a tap, the other key) is not its to discard,
      // nor is one already being finished and kept (Finish was pressed with the key still down).
      if (heldBy !== owner) return
      heldBy = null
      if (!isListening()) return
      target = null
      void controller.cancel()
    },
  })
  const discard = () => {
    heldBy = null
    target = null
    setDictationStartedByTouch(false)
    void controller.cancel()
  }
  const optionKey = createDictationKeyGesture(holdActions('key'), undefined, readDictationKey)
  const fnKey = createHoldGesture(holdActions('fn'), FN_HOLD_MS)

  // The worker hears fn in every app; only the window in front dictates.
  const onHotkey = (event: HotkeyEvent) => {
    if (event.key !== 'fn') return
    if (event.action === 'down') {
      if (document.visibilityState === 'visible' && document.hasFocus()) fnKey.press()
    } else if (event.action === 'up') fnKey.release()
    else fnKey.interrupt()
  }
  const localFn = `${HOTKEY_FN}::${Math.random().toString(36).slice(2)}`
  const offHandler = host.iii.on<HotkeyEvent>(localFn, onHotkey)
  let offObserver: (() => void) | null = null
  try {
    offObserver = host.iii.observe('voice::on-hotkey', `${localFn}::${host.iii.browserId}`)
  } catch {
    // A worker without the fn key: the dictation key still works.
  }
  void doctor(host.iii)
    .then((report) => {
      fnReady = report.fn_key?.available === true
      for (const listener of fnListeners) listener()
    })
    .catch(() => {})

  const onEscape = createEscape({
    // Only a dictation still recording is thrown away by Escape. While it is
    // finishing (stopping), Escape goes through to stop a running agent; the
    // finishing text still arrives through the held place.
    running: isListening,
    discard,
    isFor: (dialog) => (target !== null && dialog.contains(target)) || dialog.querySelector('.voice-recording-bar') !== null,
    onlyHint: onlyHintOpen,
    holdFocus: () => {
      const at = deepActiveElement()
      return () => { if (at instanceof HTMLElement && at.isConnected && deepActiveElement() !== at) at.focus({ preventScroll: true }) }
    },
  })
  const onKeyDown = (event: KeyboardEvent) => {
    onEscape(event)
    optionKey.keydown(event)
  }
  const onKeyUp = (event: KeyboardEvent) => optionKey.keyup(event)
  // A click or a scroll with the key down makes it a modifier, not dictation;
  // Voice's own controls (Finish, Discard, the mic) decide for themselves.
  const onPointer = (event: Event) => {
    if (event.target instanceof Element && event.target.closest(VOICE_CONTROLS)) return
    optionKey.pointer()
  }
  const onBlur = () => {
    optionKey.blur()
    fnKey.reset()
  }
  window.addEventListener('keydown', onKeyDown, true)
  window.addEventListener('keyup', onKeyUp, true)
  window.addEventListener('blur', onBlur)
  window.addEventListener('pointerdown', onPointer, true)
  window.addEventListener('wheel', onPointer, { capture: true, passive: true })
  window.addEventListener('contextmenu', onPointer, true)

  // The pill, in a root of its own under the worker's CSS scope.
  const pillHost = document.createElement('div')
  pillHost.dataset.iiiUi = 'voice'
  pillHost.className = 'voice-pill-host'
  // Read out, and not hidden from a screen reader by a dialog that is open over the page.
  pillHost.setAttribute('aria-live', 'polite')
  document.body.appendChild(pillHost)
  const root = createRoot(pillHost)
  let over = true
  const keptPlaces = new KeptPlaces(controller)
  const offStatus = controller.subscribe(() => {
    keptPlaces.tidy()
    if (isIdle()) {
      if (!over) keptPlaces.ended(takeOwn)
      fromKey = false
      // That dictation is over; a later one is not the hold's.
      heldBy = null
      over = true
      captured = false
      return
    }
    if (over) {
      // One that is written again goes to its own place, wherever the cursor is by now.
      const own = isWrittenAgain(controller.getState()) ? keptPlaces.take() : null
      if (own) {
        target = own.target
        held.put(own.place)
      } else if (!captured) target = fieldInFocus()
      forField = target !== null
    }
    over = false
    asSaid.end()
  })
  // Behind the lines above: whether the words are for a field is known by then.
  const held = followDictation(controller, host.chat as PlaceCapableChat | undefined, () => target === null)
  const isFromKey = () => fromKey
  root.render(<DictationPill controller={controller} fromKey={isFromKey}
    onFinish={() => void toggleDictation(controller, (text) => void finish(text))} onDiscard={discard} />)

  return {
    captureTarget,
    finish,
    insertHeard,
    destination: () => target,
    isIn: (sessionId) => held.isIn(sessionId),
    forField: () => forField,
    fnAvailable: () => fnReady,
    subscribeFn: (listener) => {
      fnListeners.add(listener)
      return () => fnListeners.delete(listener)
    },
    dispose: () => {
      // A press in progress must not start a recording after teardown.
      optionKey.dispose()
      fnKey.dispose()
      window.removeEventListener('keydown', onKeyDown, true)
      window.removeEventListener('keyup', onKeyUp, true)
      window.removeEventListener('blur', onBlur)
      window.removeEventListener('pointerdown', onPointer, true)
      window.removeEventListener('wheel', onPointer, true)
      window.removeEventListener('contextmenu', onPointer, true)
      offObserver?.()
      offHandler()
      offStatus()
      held.dispose()
      keptPlaces.dispose()
      root.unmount()
      pillHost.remove()
    },
  }
}

/** The fn availability, for a tooltip that names the right key. */
export function useFnAvailable(keys: DictationKeys): boolean {
  return useSyncExternalStore(keys.subscribeFn, keys.fnAvailable, () => false)
}

/** What shows a running dictation by itself, with its own way to end it. */
const SHOWN_BY = '.voice-recording-bar, .voice-hero, .voice-chip-root, .voice-field-mic[data-running]'

/** Whether one of them can be seen: on the screen, and not under a dialog, a sheet or another page. */
function shownElsewhere(): boolean {
  return [...document.querySelectorAll(SHOWN_BY)].some((element) => {
    // A held mic keeps its own bar; the pill's buttons must not land on it and lose the dictation.
    if (element.hasAttribute('data-holding')) return true
    const box = element.getBoundingClientRect()
    if (box.width === 0 || box.height === 0) return false
    const there = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2)
    return there !== null && (element.contains(there) || there.contains(element))
  })
}

/** Another screen or a dialog can cover the place at any time, without a word to this page. */
const LOOK_MS = 400

function DictationPill({ controller, fromKey, onFinish, onDiscard }: {
  controller: DictationController
  fromKey: () => boolean
  onFinish: () => void
  onDiscard: () => void
}) {
  const { state } = useDictation(controller)
  const active = state.status === 'starting' || state.status === 'listening' || state.status === 'stopping'
  const [needed, setNeeded] = useState(false)
  useEffect(() => {
    if (!active) return
    const look = () => setNeeded(!shownElsewhere())
    // A key's comes at once, as soon as the composer had its turn to draw a bar; the mic's own bar is there first.
    const first = window.setTimeout(look, fromKey() ? 40 : LOOK_MS)
    const timer = window.setInterval(look, LOOK_MS)
    return () => {
      window.clearTimeout(first)
      window.clearInterval(timer)
      setNeeded(false)
    }
  }, [active, fromKey])
  if (!active || !needed) return null
  const stopping = state.status === 'stopping'
  const says = state.silence && !stopping ? state.silence : null
  return (
    <div className="voice-pill" data-status={state.status}>
      {says ? null : (
        <LiveWaveform
          className="voice-pill-wave"
          active={state.status === 'listening'}
          processing={stopping}
          getAnalyser={controller.getAnalyser}
          fadeWidth={16}
        />
      )}
      <span className="voice-pill-label" role={says ? 'alert' : undefined}>{says ?? (stopping ? 'Writing…' : 'Listening')}</span>
      {stopping ? null : (
        // The cursor stays where the words go.
        // biome-ignore lint/a11y/noStaticElementInteractions: it only keeps the focus where it is
        <span className="voice-pill-ends" onMouseDown={(event) => event.preventDefault()}>
          <button type="button" className="voice-turn-action" aria-label="Discard dictation" title="Discard" onClick={onDiscard}><X size={16} /></button>
          <button type="button" className="voice-turn-action" aria-label="Finish dictation" title="Finish" onClick={onFinish}><Check size={16} /></button>
        </span>
      )}
    </div>
  )
}
