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
 * fn), the dictation key by the page. While a key dictation runs and the
 * composer's own recording bar is not on screen, a small pill at the bottom
 * of the window shows it listening.
 */

import type { Host } from '@iii-dev/console-ui'
import { copyText } from '@iii-dev/console-ui/format'
import { useSyncExternalStore } from 'react'
import { createRoot } from 'react-dom/client'
import { doctor } from '../lib/client'
import type { AsSaid } from '../lib/as-said'
import { type DictationController, useDictation } from '../lib/dictation'
import { createDictationKeyGesture, createHoldGesture } from '../lib/dictation-key'
import { readDictationKey } from '../lib/dictation-key-setting'
import { deepActiveElement, editableTarget } from '../lib/focus-target'
import { fit } from '../lib/fit'
import { followDictation, type PlaceCapableChat, setPressedMic } from '../lib/held-place'
import { LiveWaveform } from '../lib/live-waveform'
import { deliverTranscript, toggleDictation } from '../lib/mic'

/** fn held this long is push-to-talk: short enough to feel instant, long
    enough that fn+arrow or fn+delete never opens the mic. */
const FN_HOLD_MS = 180
const HOTKEY_FN = 'iii::voice-ui::hotkey'
/** Voice's own dictation controls: a press on them is not a modifier click. */
const VOICE_CONTROLS = '.voice-composer-action, .voice-recording-bar, .voice-chip-root, .voice-pill, .voice-hero'

interface HotkeyEvent {
  key: string
  action: 'down' | 'up' | 'chord'
}

export interface DictationKeys {
  /** Remember the focused field, as a key or command starts dictation. */
  captureTarget(): void
  /** Deliver finished text to the remembered field, else the composer. */
  finish(text: string): void
  /** Whether the worker hears fn (for tooltips). */
  fnAvailable(): boolean
  subscribeFn(listener: () => void): () => void
}

export function installDictationKeys(host: Host, controller: DictationController, asSaid: AsSaid): DictationKeys & { dispose(): void } {
  /** The field that had focus when the running dictation began. */
  let target: HTMLElement | null = null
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

  const held = followDictation(controller, host.chat as PlaceCapableChat | undefined)

  const captureTarget = () => {
    if (!isIdle()) return
    target = editableTarget(deepActiveElement())
    setPressedMic(null)
  }
  const finish = (text: string) => {
    const field = target
    target = null
    const said = controller.lastSaid()
    const place = held.take()
    const tell = (copied: boolean) =>
      controller.tell(
        copied
          ? 'The text did not reach the chat you dictated in. It is in your clipboard.'
          : `The text did not reach the chat you dictated in. You said: ${text}`,
      )
    void deliverTranscript(
      host,
      text,
      field,
      (where, typedInto) => {
        if (said) asSaid.begin(said, where, typedInto)
      },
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
    ).then((delivered) => {
      if (place && delivered !== 'composer') tell(delivered === 'clipboard')
    })
  }
  const keyToggle = () => {
    if (isIdle()) {
      captureTarget()
      fromKey = true
    }
    void toggleDictation(controller, finish)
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

  const onKeyDown = (event: KeyboardEvent) => optionKey.keydown(event)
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
  document.body.appendChild(pillHost)
  const root = createRoot(pillHost)
  const offStatus = controller.subscribe(() => {
    if (isIdle()) {
      fromKey = false
      // That dictation is over; a later one is not the hold's.
      heldBy = null
    } else asSaid.end()
  })
  root.render(<DictationPill controller={controller} fromKey={() => fromKey} />)

  return {
    captureTarget,
    finish,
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
      root.unmount()
      pillHost.remove()
    },
  }
}

/** The fn availability, for a tooltip that names the right key. */
export function useFnAvailable(keys: DictationKeys): boolean {
  return useSyncExternalStore(keys.subscribeFn, keys.fnAvailable, () => false)
}

/** The composer's own recording bar is on screen: it shows the dictation. */
function composerBarVisible(): boolean {
  const bar = document.querySelector('.voice-recording-bar')
  if (!(bar instanceof HTMLElement)) return false
  const box = bar.getBoundingClientRect()
  return box.width > 0 && box.height > 0 && box.bottom > 0 && box.top < window.innerHeight
}

function DictationPill({ controller, fromKey }: { controller: DictationController; fromKey: () => boolean }) {
  const { state } = useDictation(controller)
  const active = state.status === 'starting' || state.status === 'listening' || state.status === 'stopping'
  if (!active || !fromKey() || composerBarVisible()) return null
  const stopping = state.status === 'stopping'
  return (
    <div className="voice-pill" data-status={state.status} role="status" aria-live="polite">
      <LiveWaveform
        className="voice-pill-wave"
        active={state.status === 'listening'}
        processing={stopping}
        getAnalyser={controller.getAnalyser}
        fadeWidth={16}
      />
      <span className="voice-pill-label">{stopping ? 'Writing…' : 'Listening'}</span>
    </div>
  )
}
