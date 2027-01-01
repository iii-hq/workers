import { oncePerBrowser } from '@/lib/once-per-browser'
import type { StatusChangedEvent } from '@/lib/sessions/types'

const ENABLED_KEY = 'iii-completion-bell-enabled'
const PREFERENCE_EVENT = 'iii-completion-bell-preference'

export type CompletionBellKind = 'completed' | 'failed'

export interface BellConversation {
  parentId?: string
  depth?: number
  /** True only after authoritative session metadata established hierarchy. */
  hierarchyResolved?: boolean
  status?: StatusChangedEvent['status']
  serverStatusUpdatedAt?: number
}

type AudioContextConstructor = new () => AudioContext

let audioContext: AudioContext | null = null
/** The harness says which device rings, and for what (`lib/notices`). */
let noticesRing = false

/** While `on`, a chat's end no longer rings by itself in this window. */
export function leaveBellToNotices(on: boolean): void {
  noticesRing = on
}

/** Reset the module singleton between isolated browser-behavior tests. */
export function __resetCompletionBellForTests(): void {
  audioContext = null
  noticesRing = false
}

export function loadCompletionBellEnabled(): boolean {
  if (typeof window === 'undefined') return true
  try {
    return localStorage.getItem(ENABLED_KEY) !== 'false'
  } catch {
    return true
  }
}

export function saveCompletionBellEnabled(enabled: boolean): void {
  try {
    localStorage.setItem(ENABLED_KEY, String(enabled))
  } catch {
    /* best-effort browser preference */
  }
  window.dispatchEvent(new Event(PREFERENCE_EVENT))
}

export function subscribeCompletionBellPreference(
  listener: () => void,
): () => void {
  const onStorage = (event: StorageEvent) => {
    if (event.key === ENABLED_KEY) listener()
  }
  window.addEventListener(PREFERENCE_EVENT, listener)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener(PREFERENCE_EVENT, listener)
    window.removeEventListener('storage', onStorage)
  }
}

function audioContextConstructor(): AudioContextConstructor | undefined {
  if (typeof window === 'undefined') return undefined
  return (
    window.AudioContext ??
    (
      window as typeof window & {
        webkitAudioContext?: AudioContextConstructor
      }
    ).webkitAudioContext
  )
}

/** Unlock Web Audio from a user gesture so a later completion can ring. */
export async function unlockCompletionBell(): Promise<boolean> {
  const AudioContextImpl = audioContextConstructor()
  if (!AudioContextImpl) return false

  try {
    audioContext ??= new AudioContextImpl()
    if (audioContext.state === 'suspended') await audioContext.resume()
    return audioContext.state === 'running'
  } catch (error) {
    console.warn('[iii-bell] could not unlock completion audio', error)
    return false
  }
}

/** Arm audio on the first interaction; browsers otherwise block later sound. */
export function armCompletionBell(): () => void {
  if (typeof window === 'undefined') return () => undefined

  const unlock = () => {
    cleanup()
    void unlockCompletionBell()
  }
  const cleanup = () => {
    window.removeEventListener('pointerdown', unlock, true)
    window.removeEventListener('keydown', unlock, true)
  }

  window.addEventListener('pointerdown', unlock, {
    capture: true,
    once: true,
  })
  window.addEventListener('keydown', unlock, { capture: true, once: true })
  return cleanup
}

function scheduleTone(
  context: AudioContext,
  frequency: number,
  startsAt: number,
  duration: number,
  peak: number,
): void {
  const oscillator = context.createOscillator()
  const gain = context.createGain()
  oscillator.type = 'sine'
  oscillator.frequency.setValueAtTime(frequency, startsAt)
  gain.gain.setValueAtTime(0.0001, startsAt)
  gain.gain.exponentialRampToValueAtTime(peak, startsAt + 0.018)
  gain.gain.exponentialRampToValueAtTime(0.0001, startsAt + duration)
  oscillator.connect(gain)
  gain.connect(context.destination)
  oscillator.start(startsAt)
  oscillator.stop(startsAt + duration + 0.02)
}

/** Play a short synthesized bell; no audio asset or notification permission. */
export async function playCompletionBell(
  kind: CompletionBellKind = 'completed',
  force = false,
): Promise<boolean> {
  if (!force && !loadCompletionBellEnabled()) return false
  if (!(await unlockCompletionBell()) || !audioContext) return false

  try {
    const startsAt = audioContext.currentTime + 0.015
    if (kind === 'failed') {
      scheduleTone(audioContext, 392, startsAt, 0.2, 0.07)
      scheduleTone(audioContext, 293.66, startsAt + 0.16, 0.32, 0.06)
    } else {
      scheduleTone(audioContext, 783.99, startsAt, 0.18, 0.055)
      scheduleTone(audioContext, 1046.5, startsAt + 0.13, 0.36, 0.05)
    }
    return true
  } catch (error) {
    console.warn('[iii-bell] could not play completion audio', error)
    return false
  }
}

/** A window nobody has clicked in yet may wait forever for its sound. */
const UNLOCK_MS = 500

/** The bell, or `false` at once where it can't be heard now. */
export async function playBellIfReady(
  kind: CompletionBellKind,
): Promise<boolean> {
  let timer: ReturnType<typeof setTimeout> | undefined
  const ready = await Promise.race([
    unlockCompletionBell(),
    new Promise<false>((resolve) => {
      timer = setTimeout(() => resolve(false), UNLOCK_MS)
    }),
  ])
  clearTimeout(timer)
  return ready && playCompletionBell(kind)
}

export function shouldRingCompletionBell(
  event: StatusChangedEvent,
  conversation: BellConversation | undefined,
): boolean {
  if (!conversation?.hierarchyResolved) return false
  if (conversation.parentId || (conversation.depth ?? 0) > 0) return false
  if (conversation.status !== 'working') return false
  if (
    conversation.serverStatusUpdatedAt !== undefined &&
    event.timestamp < conversation.serverStatusUpdatedAt
  ) {
    return false
  }
  if (event.status_reason === 'stopped') return false
  if (event.previous_status !== 'working') return false
  if (event.status !== 'done' && event.status !== 'error') return false
  return true
}

/** A sound that comes later than this tells nobody anything. */
const LATE_MS = 10_000

/** Claim and ring once for one live top-level terminal status event. */
export async function ringForCompletionEvent(
  event: StatusChangedEvent,
  conversation: BellConversation | undefined,
): Promise<boolean> {
  if (noticesRing || !loadCompletionBellEnabled()) return false
  if (!shouldRingCompletionBell(event, conversation)) return false
  // A tab nobody has clicked in yet waits here for its first click: before the
  // claim, or it keeps every other tab silent meanwhile.
  const asked = Date.now()
  if (!(await unlockCompletionBell())) return false
  const stillWanted = () => !noticesRing && Date.now() - asked <= LATE_MS
  if (!stillWanted()) return false
  const eventKey = `${event.session_id}:${event.status}:${event.timestamp}`
  return oncePerBrowser(eventKey, async () => {
    if (!stillWanted() || audioContext?.state !== 'running') return false
    return playCompletionBell(event.status === 'error' ? 'failed' : 'completed')
  })
}
