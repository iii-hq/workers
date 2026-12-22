/** The person's row of keys: kept on the device, in the order they chose. */

import { createSignal, iii, type KnownIcon } from '@iii-dev/native-ui'

/** A chord as `computer::act` takes it, joined with `+`: `ctrl+c`. */
export type Chord = string

export const DEFAULT_KEYS: Chord[] = [
  'escape',
  'tab',
  'enter',
  'backspace',
  'left',
  'up',
  'down',
  'right',
  'ctrl+c',
  'ctrl+v',
]

/** Offered on the Keys page, beside the ones already in the row. */
export const SUGGESTED: Chord[] = [
  ...DEFAULT_KEYS,
  'ctrl+z',
  'ctrl+a',
  'ctrl+s',
  'ctrl+f',
  'ctrl+l',
  'ctrl+t',
  'ctrl+w',
  'alt+tab',
  'alt+f4',
  'delete',
  'home',
  'end',
  'pageup',
  'pagedown',
  'space',
  'super',
]

const NAMES = new Map<string, string>([
  ['escape', 'esc'],
  ['backspace', '⌫'],
  ['delete', 'del'],
  ['pageup', 'page up'],
  ['pagedown', 'page down'],
  ['ctrl+c', 'Copy'],
  ['ctrl+v', 'Paste'],
  ['ctrl+x', 'Cut'],
  ['ctrl+z', 'Undo'],
  ['ctrl+a', 'Select all'],
  ['ctrl+s', 'Save'],
  ['ctrl+f', 'Find'],
  ['ctrl+l', 'Address'],
  ['ctrl+t', 'New tab'],
  ['ctrl+w', 'Close tab'],
  ['alt+tab', 'Next window'],
  ['alt+f4', 'Close window'],
])

const ARROWS = new Map<string, KnownIcon>([
  ['left', 'arrow-left'],
  ['up', 'arrow-up'],
  ['down', 'arrow-down'],
  ['right', 'arrow-right'],
])

export const keyName = (chord: Chord): string => NAMES.get(chord) ?? chord
export const keyIcon = (chord: Chord): KnownIcon | null => ARROWS.get(chord) ?? null

/** The same shortcut on a Mac, where it is another chord. */
const ON_MAC = new Map<string, string>([
  ['alt+tab', 'cmd+tab'],
  ['alt+f4', 'cmd+q'],
])

/** What to press on a desktop of `os` for a key of the row: Copy is `cmd+c` on a Mac. */
export function chordKeys(chord: Chord, os = ''): string[] {
  const mac = os === 'macos' && NAMES.has(chord)
  return (mac ? (ON_MAC.get(chord) ?? chord.replace(/^ctrl\+/, 'cmd+')) : chord).split('+')
}

const MAX_KEYS = 24
const PART = /^([a-z0-9]{1,12}|[^\s\w+])$/

/** What a person typed as a chord, or null: `Ctrl + Shift + T` is `ctrl+shift+t`. */
export function chordOf(text: string): Chord | null {
  const parts = text
    .toLowerCase()
    .split('+')
    .map((p) => p.trim())
  return parts.length <= 4 && parts.every((p) => PART.test(p)) ? parts.join('+') : null
}

const [keys, setKeysSignal] = createSignal<Chord[]>(DEFAULT_KEYS)

export { keys }

export function setKeys(next: Chord[]): void {
  const kept = [...new Set(next)].slice(0, MAX_KEYS)
  setKeysSignal(kept)
  iii.storage.set('keys', kept).catch(() => iii.ui.toast("Couldn't keep your keys on this device", 'error'))
}

export async function loadKeys(): Promise<void> {
  try {
    const kept = await iii.storage.get('keys')
    if (Array.isArray(kept)) {
      const good = kept.filter((k): k is string => typeof k === 'string' && chordOf(k) === k)
      if (good.length > 0 || kept.length === 0) setKeysSignal(good)
    }
  } catch {
    // The defaults do.
  }
}
