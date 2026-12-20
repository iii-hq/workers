import { useSyncExternalStore } from 'react'
import { bootEngineId } from '@/lib/engine-storage'
import { HOME_ENGINE_ID } from '@/lib/engines'
import {
  addWorkersWithProgress,
  fetchOnboardingState,
  installedWorkerNames,
  readableError,
} from '@/lib/onboarding/api'
import { awaitFunctions, missingFunctions } from '@/lib/onboarding/functions'
import {
  getExtComposerActions,
  type RegisteredComposerAction,
  subscribeExtComposerActions,
} from '@/lib/ui-slots'

/**
 * Dictation is the voice worker's: its UI registers the composer mic. A
 * stack without that worker (every new stack: the default template has no
 * voice) would show no mic at all, so the ADE keeps one of its own in the
 * composer until the worker's takes over. This module is that stand-in's
 * state: installing voice through compose, once in the background on a
 * stack that lacks it, and on demand from the stand-in mic, which then
 * starts dictating as soon as the worker's mic is there.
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
/** The background install waits this long after the ADE loads. */
const AUTO_INSTALL_DELAY_MS = 8_000
/** While the first-run wizard is open, look again this often. */
const FIRST_RUN_RECHECK_MS = 30_000
/** Per browser: the background install is tried once per ADE origin. */
const AUTO_INSTALL_KEY = 'ade.voice.auto-install'

let state: VoiceSetupState = { phase: 'idle' }
const listeners = new Set<() => void>()
let running: Promise<void> | null = null
/** Start dictating once the worker's mic registers (the person asked). */
let startWhenReady = false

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

/** Resolve with the worker's mic once its UI registered it. */
function waitForVoiceAction(): Promise<RegisteredComposerAction> {
  const present = voiceAction()
  if (present) return Promise.resolve(present)
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      off()
      reject(new Error('voice is running but its microphone did not load'))
    }, ACTION_TIMEOUT_MS)
    const off = subscribeExtComposerActions(() => {
      const action = voiceAction()
      if (!action) return
      clearTimeout(timer)
      off()
      resolve(action)
    })
  })
}

/**
 * Add the voice worker (a no-op when it already runs) and wait for its mic.
 * `start` begins dictation once the mic is there: the stand-in was clicked.
 * A second call while one runs joins it, and only ever adds the start.
 */
export function installVoice({
  start = false,
}: {
  start?: boolean
} = {}): Promise<void> {
  if (start) startWhenReady = true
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
      if (startWhenReady) {
        startWhenReady = false
        // Let the worker's mic mount in place of the stand-in first, so
        // its recording bar has somewhere to show.
        requestAnimationFrame(() => action.command?.run?.())
      }
    } catch (error) {
      startWhenReady = false
      setState({ phase: 'failed', error: readableError(error) })
    } finally {
      running = null
    }
  })()
  return running
}

function autoInstallTried(): boolean {
  try {
    return localStorage.getItem(AUTO_INSTALL_KEY) !== null
  } catch {
    return true
  }
}

function markAutoInstallTried() {
  try {
    localStorage.setItem(AUTO_INSTALL_KEY, new Date().toISOString())
  } catch {
    // private mode: the stand-in mic still installs on click
  }
}

let autoInstallScheduled = false

/** The first-run wizard is open (or about to open) on this ADE. */
async function firstRunPending(): Promise<boolean> {
  const onboarding = await fetchOnboardingState()
  return onboarding?.status === 'new' && onboarding.auto_open !== false
}

/**
 * On a stack without voice, add it in the background once, so a new
 * person's mic works by the time they reach for it. Waits for the first-run
 * wizard to finish (its own compose adds come first). Tried once per
 * browser: someone who removes voice later is not overruled, and the
 * stand-in mic still offers it. Skipped when compose is not there to ask,
 * and on an engine picked in the switcher: that is another machine (a
 * teammate's, an iii Cloud computer), whose workers aren't this browser's
 * to add, and whose voice worker couldn't hear this mic anyway.
 */
export function scheduleVoiceAutoInstall(): () => void {
  if (
    autoInstallScheduled ||
    autoInstallTried() ||
    bootEngineId() !== HOME_ENGINE_ID
  ) {
    return () => {}
  }
  autoInstallScheduled = true
  let cancelled = false
  let timer: ReturnType<typeof setTimeout> | undefined
  const attempt = async () => {
    try {
      if (cancelled || voiceAction()) return
      if (await firstRunPending()) {
        if (!cancelled) timer = setTimeout(attempt, FIRST_RUN_RECHECK_MS)
        return
      }
      const missing = await missingFunctions([
        'compose::add',
        'compose::operation',
      ])
      if (cancelled || missing.length > 0) return
      if ((await installedWorkerNames()).has(VOICE_WORKER)) return
      if (cancelled) return
      markAutoInstallTried()
      await installVoice()
    } catch {
      // Best effort: the stand-in mic says what failed and retries on click.
    }
  }
  timer = setTimeout(attempt, AUTO_INSTALL_DELAY_MS)
  return () => {
    cancelled = true
    clearTimeout(timer)
    autoInstallScheduled = false
  }
}
