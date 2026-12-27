/**
 * The one-key dictation gesture: tap the dictation key to start and tap
 * again to stop, or hold it and talk and let go to finish — the way an OS
 * dictation key works. The key is the right Option (Alt) key unless the
 * person picks another on the Voice page (`DictationKeyId`), or turns it off.
 *
 * Right Option by default because a browser hears it alone on a Mac, where
 * Chromium and WebKit drop the bare fn (globe) key before the page sees
 * it. Every choice also works with other keys (⌥E types a character,
 * Shift+A a capital), so only a clean press counts: any other key while it
 * is down cancels the gesture, and a dictation only starts on release or
 * once it has been held alone.
 */

/** Held alone this long, the press is push-to-talk rather than a tap. */
export const DICTATION_KEY_HOLD_MS = 350

export interface DictationKeyActions {
  /** A clean tap: start when idle, stop and deliver when listening. */
  toggle(): void
  /** The key has been held alone past the threshold: start listening. */
  holdStart(): void
  /** The held key was released: stop and deliver. */
  holdEnd(): void
  /** The hold turned out to be a chord: discard what it recorded. */
  holdCancel?(): void
}

interface KeyLike {
  key: string
  code: string
  repeat?: boolean
  metaKey: boolean
  ctrlKey: boolean
  shiftKey: boolean
  altKey?: boolean
}

/** The keys a person can dictate with: each a lone key a browser hears, or none. */
export type DictationKeyId = 'right_alt' | 'right_ctrl' | 'right_shift' | 'right_meta' | 'off'

export const DEFAULT_DICTATION_KEY: DictationKeyId = 'right_alt'

type Modifier = 'altKey' | 'ctrlKey' | 'shiftKey' | 'metaKey'

/** `own` is the modifier flag the key sets on its own events; the others must be up. */
const KEYS: Record<Exclude<DictationKeyId, 'off'>, { code: string; key: string; own: Modifier }> = {
  right_alt: { code: 'AltRight', key: 'Alt', own: 'altKey' },
  right_ctrl: { code: 'ControlRight', key: 'Control', own: 'ctrlKey' },
  right_shift: { code: 'ShiftRight', key: 'Shift', own: 'shiftKey' },
  right_meta: { code: 'MetaRight', key: 'Meta', own: 'metaKey' },
}
const MODIFIERS: readonly Modifier[] = ['altKey', 'ctrlKey', 'shiftKey', 'metaKey']

/** A stored value, or anything else, as a key id: unknown values fall back to the default. */
export function parseDictationKey(value: unknown): DictationKeyId {
  return value === 'off' || (typeof value === 'string' && Object.hasOwn(KEYS, value))
    ? (value as DictationKeyId)
    : DEFAULT_DICTATION_KEY
}

/** The key's name for tooltips and the picker, in the platform's words. */
export function dictationKeyLabel(id: DictationKeyId, mac: boolean): string {
  switch (id) {
    case 'right_alt':
      return mac ? 'Right ⌥' : 'Right Alt'
    case 'right_ctrl':
      return mac ? 'Right ⌃' : 'Right Ctrl'
    case 'right_shift':
      return mac ? 'Right ⇧' : 'Right Shift'
    case 'right_meta':
      return mac ? 'Right ⌘' : 'Right Windows key'
    default:
      return 'Off'
  }
}

/**
 * The chosen dictation key on its own (the right Option key by default).
 * AltGr layouts report `AltGraph` (Linux) or Control+Alt (Windows), so they
 * never match the right Option key.
 */
export function isDictationKey(event: KeyLike, id: DictationKeyId = DEFAULT_DICTATION_KEY): boolean {
  if (id === 'off') return false
  const spec = KEYS[id]
  return event.code === spec.code && event.key === spec.key &&
    MODIFIERS.every((modifier) => modifier === spec.own || !event[modifier])
}

type Timers = { set: (fn: () => void, ms: number) => number; clear: (id: number) => void }

const windowTimers: Timers = {
  set: (fn, ms) => window.setTimeout(fn, ms),
  clear: (id) => window.clearTimeout(id),
}

/**
 * Tap-or-hold on one key, whatever reports it: a press held alone past
 * `holdMs` talks until release; a quick clean press toggles; anything
 * pressed with it (`interrupt`) before the hold makes it a shortcut.
 */
export function createHoldGesture(actions: DictationKeyActions, holdMs: number, timers: Timers = windowTimers) {
  /** The key is down and nothing else has been pressed with it. */
  let clean = false
  let holding = false
  let timer: number | null = null

  const clearTimer = () => {
    if (timer !== null) timers.clear(timer)
    timer = null
  }

  return {
    press() {
      if (clean || holding) return
      clean = true
      timer = timers.set(() => {
        timer = null
        if (!clean) return
        holding = true
        actions.holdStart()
      }, holdMs)
    },
    release() {
      clearTimer()
      if (holding) actions.holdEnd()
      else if (clean) actions.toggle()
      clean = false
      holding = false
    },
    /** Another key went down with it: a shortcut, unless already talking. */
    interrupt() {
      if (clean && !holding) {
        clean = false
        clearTimer()
      }
    },
    /** The release will never come (the window lost focus): finish. */
    reset() {
      clearTimer()
      if (holding) actions.holdEnd()
      clean = false
      holding = false
    },
    /** It was a chord after all, held long enough to start talking: throw the dictation away. */
    abort() {
      clearTimer()
      if (holding) actions.holdCancel?.()
      clean = false
      holding = false
    },
    /** Teardown: drop a pending hold without running any action. */
    dispose() {
      clearTimer()
      clean = false
      holding = false
    },
  }
}

/**
 * `keyId` is read on every event, so a new choice applies at once.
 * `pointer` is for the page's other input (a click, a wheel, a context
 * menu): with the key down it is a modifier click (Shift+click extends a
 * selection, ⌘/Ctrl/⌥+click opens a tab or adds a cursor), not dictation,
 * so it ends the gesture and throws away what its hold recorded, whatever
 * the key.
 */
export function createDictationKeyGesture(
  actions: DictationKeyActions,
  timers: Timers = windowTimers,
  keyId: () => DictationKeyId = () => DEFAULT_DICTATION_KEY,
) {
  const gesture = createHoldGesture(actions, DICTATION_KEY_HOLD_MS, timers)
  /** The key that started the press, released by its own key-up whatever the choice is by then. */
  let pressed: string | null = null
  const other = () => {
    // Right Option keeps talking (it is rarely a chord). The other keys are
    // everyday modifiers: a slow Ctrl…C or Shift…A that reached the hold
    // was a shortcut, so its dictation is thrown away.
    if (pressed !== null && pressed !== KEYS.right_alt.code) gesture.abort()
    else gesture.interrupt()
  }
  return {
    keydown(event: KeyLike) {
      if (isDictationKey(event, keyId())) {
        if (!event.repeat) {
          pressed = event.code
          gesture.press()
        }
        return
      }
      // Another key with it down is a shortcut or a ⌥ character, not dictation.
      other()
    },
    keyup(event: KeyLike) {
      if (pressed !== null && event.code === pressed) {
        pressed = null
        gesture.release()
      }
    },
    pointer: () => gesture.abort(),
    /** The window lost focus mid-press: the key-up will never come. */
    blur() {
      pressed = null
      gesture.reset()
    },
    /** Teardown: forget the press, with no action. */
    dispose() {
      pressed = null
      gesture.dispose()
    },
  }
}
