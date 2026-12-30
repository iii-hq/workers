/**
 * The local model leaves memory after a few minutes without use, and loading
 * it again takes a second or more: the first words of a dictation came late.
 * So it is loaded when one is likely to begin: the pointer or the focus is on
 * the microphone, or, in a browser somebody dictated in during the last day,
 * the caret is in the message box or somebody writes there. Most dictations
 * start from a key and never touch the microphone. The worker downloads nothing
 * for it, and loads only what a dictation would load.
 */

import type { Host } from '@iii-dev/console-ui'
import { dictationPrepare } from './client'
import type { DictationController } from './dictation'
import { deepActiveElement, isChatComposer } from './focus-target'

export const DICTATED_AT = 'iii-voice-dictated-at'
const LATELY_MS = 24 * 60 * 60 * 1000
/** One request in this time; a model stays longer than that, unless it's set to leave after a minute. */
const AGAIN_MS = 30_000

export interface Ready {
  /** A dictation is likely to begin soon. */
  soon(): void
}

function dictatedLately(): boolean {
  try {
    const at = Number(window.localStorage.getItem(DICTATED_AT))
    return at > 0 && Date.now() - at < LATELY_MS
  } catch {
    // Storage can be blocked: then only the microphone loads it.
    return false
  }
}

function noteDictated(): void {
  try {
    window.localStorage.setItem(DICTATED_AT, String(Date.now()))
  } catch {
    // See `dictatedLately`.
  }
}

export function installReady(host: Host, controller: DictationController): Ready & { dispose(): void } {
  let askedAt = Number.NEGATIVE_INFINITY
  const soon = () => {
    const { status } = controller.getState()
    if ((status !== 'idle' && status !== 'error') || Date.now() - askedAt < AGAIN_MS) return
    askedAt = Date.now()
    // Whatever is wrong, the dictation itself says it.
    dictationPrepare(host.iii).catch(() => undefined)
  }
  const look = (field: unknown) => {
    if (field instanceof HTMLElement && isChatComposer(field) && dictatedLately()) soon()
  }
  const onUse = (event: Event) => look(event.composedPath()[0])
  let was = controller.getState().status
  const unsubscribe = controller.subscribe(() => {
    const { status } = controller.getState()
    if (status === 'listening' && was !== 'listening') noteDictated()
    was = status
  })
  // Writing counts too: the caret may stay there for longer than the model does.
  document.addEventListener('focusin', onUse, true)
  document.addEventListener('input', onUse, true)
  look(deepActiveElement())
  return {
    soon,
    dispose() {
      unsubscribe()
      document.removeEventListener('focusin', onUse, true)
      document.removeEventListener('input', onUse, true)
    },
  }
}
