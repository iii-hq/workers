import { useSyncExternalStore } from 'react'
import { addWorkersWithProgress, readableError } from '@/lib/onboarding/api'
import { awaitFunctions } from '@/lib/onboarding/functions'
import {
  getExtComposerActions,
  type RegisteredComposerAction,
  subscribeExtComposerActions,
} from '@/lib/ui-slots'

/**
 * The ADE shows a stand-in mic until the voice worker registers its own.
 * Only a click on the stand-in requests installation and dictation.
 */
export const VOICE_WORKER = 'voice'
/** The voice worker's composer action (`voice/ui`, `createVoiceComposerAction`). */
export const VOICE_ACTION_ID = 'voice-dictate'

export type VoiceSetupState =
  | { phase: 'idle' }
  | { phase: 'installing'; note: string | null }
  | { phase: 'failed'; error: string }

/** How long the worker's mic may take to register after voice connects. */
const ACTION_TIMEOUT_MS = 60_000
/** Voice puts an action without a command there while dictation is off, or until it knows. */
const OFF_FOR_SURE_MS = 5_000

let state: VoiceSetupState = { phase: 'idle' }
const listeners = new Set<() => void>()
let running: Promise<void> | null = null

function setState(next: VoiceSetupState) {
  state = next
  for (const listener of listeners) listener()
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** Where voice setup stands now. */
export function readVoiceSetup(): VoiceSetupState {
  return state
}

export function useVoiceSetup(): VoiceSetupState {
  return useSyncExternalStore(subscribe, readVoiceSetup, readVoiceSetup)
}

function voiceAction(): RegisteredComposerAction | undefined {
  return getExtComposerActions().find((action) => action.id === VOICE_ACTION_ID)
}

/**
 * Resolve with the worker's mic once its UI registered it: one that can start,
 * or, where dictation stays switched off, the one that says so.
 */
function waitForVoiceAction(): Promise<RegisteredComposerAction> {
  return new Promise((resolve, reject) => {
    let offTimer: ReturnType<typeof setTimeout> | undefined
    const end = () => {
      clearTimeout(timer)
      clearTimeout(offTimer)
      unsubscribe()
    }
    const timer = setTimeout(() => {
      end()
      reject(new Error('voice is running but its microphone did not load'))
    }, ACTION_TIMEOUT_MS)
    const look = () => {
      const action = voiceAction()
      clearTimeout(offTimer)
      if (action?.command) {
        end()
        resolve(action)
      } else if (action) {
        offTimer = setTimeout(() => {
          end()
          resolve(action)
        }, OFF_FOR_SURE_MS)
      }
    }
    const unsubscribe = subscribeExtComposerActions(look)
    look()
  })
}

/** Concurrent clicks share one installation and one start of dictation. */
export function installVoice(): Promise<void> {
  if (running) return running
  setState({ phase: 'installing', note: null })
  running = (async () => {
    try {
      await awaitFunctions(['compose::add', 'compose::operation'], {
        report: ({ note }) => setState({ phase: 'installing', note }),
      })
      await addWorkersWithProgress([VOICE_WORKER], ({ note }) =>
        setState({ phase: 'installing', note: note ?? null }),
      )
      setState({ phase: 'installing', note: 'Loading the microphone' })
      const action = await waitForVoiceAction()
      setState({ phase: 'idle' })
      // Let the worker's mic mount in place of the stand-in first, so
      // its recording bar has somewhere to show.
      requestAnimationFrame(() => action.command?.run?.())
    } catch (error) {
      setState({ phase: 'failed', error: readableError(error) })
    } finally {
      running = null
    }
  })()
  return running
}
