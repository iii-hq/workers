/** The keys beside a screen that is driven: which ones there are, and how a computer has them. */
import type { KnownIcon } from '@iii-dev/native-ui'

/** Keys pressed at once, joined as they are said: `ctrl+c`. */
export type Chord = string

interface Face {
  id: string
  /** What stands on it. */
  face: string
  /** What a screen reader says, when that is more. */
  name?: string
  icon?: KnownIcon
  /** Drawn on it in place of a word that has no room there. */
  mark?: KnownIcon
}

const FACES = new Map<Chord, Face>([
  ['esc', { id: 'key-esc', face: 'esc', name: 'Escape' }],
  ['tab', { id: 'key-tab', face: 'tab', name: 'Tab' }],
  ['enter', { id: 'key-enter', face: 'Enter', mark: 'corner-down-left' }],
  ['backspace', { id: 'key-del', face: 'del', name: 'Delete' }],
  ['left', { id: 'key-left', face: 'Left', icon: 'arrow-left' }],
  ['up', { id: 'key-up', face: 'Up', icon: 'arrow-up' }],
  ['down', { id: 'key-down', face: 'Down', icon: 'arrow-down' }],
  ['right', { id: 'key-right', face: 'Right', icon: 'arrow-right' }],
  // Plays and pauses: a film never takes a tap on what moves in it.
  ['space', { id: 'key-space', face: 'Space' }],
  ['ctrl+c', { id: 'chord-copy', face: 'Copy' }],
  ['ctrl+v', { id: 'chord-paste', face: 'Paste' }],
  ['ctrl+z', { id: 'chord-undo', face: 'Undo' }],
  ['ctrl+a', { id: 'chord-select-all', face: 'Select all' }],
  ['ctrl+l', { id: 'chord-address', face: 'Address' }],
  ['ctrl+f', { id: 'chord-find', face: 'Find' }],
  ['ctrl+w', { id: 'chord-close-tab', face: 'Close tab' }],
])
/** Offered beside them. */
const MORE = new Map<Chord, Face>([
  ['ctrl+x', { id: 'chord-cut', face: 'Cut' }],
  ['ctrl+s', { id: 'chord-save', face: 'Save' }],
  ['ctrl+t', { id: 'chord-new-tab', face: 'New tab' }],
  ['ctrl+r', { id: 'chord-reload', face: 'Reload' }],
  ['alt+tab', { id: 'chord-next-window', face: 'Next window' }],
  ['alt+f4', { id: 'chord-close-window', face: 'Close window' }],
  ['delete', { id: 'key-delete', face: 'fwd del', name: 'Forward delete' }],
  ['home', { id: 'key-home', face: 'home', name: 'Home' }],
  ['end', { id: 'key-end', face: 'end', name: 'End' }],
  ['pageup', { id: 'key-pageup', face: 'pg up', name: 'Page up' }],
  ['pagedown', { id: 'key-pagedown', face: 'pg dn', name: 'Page down' }],
  ['super', { id: 'key-super', face: 'super', name: 'Super' }],
])

/** The ones a phone's keyboard doesn't have, and what people reach for most. */
export const FIRST: readonly Chord[] = [...FACES.keys()]
export const OFFERED: readonly Chord[] = [...FIRST, ...MORE.keys()]

const known = (chord: Chord): Face | undefined => FACES.get(chord) ?? MORE.get(chord)
export const tagOf = (chord: Chord): string => known(chord)?.id ?? `chord-${chord}`
export const faceOf = (chord: Chord): string => known(chord)?.face ?? chord
export const saidOf = (chord: Chord): string => known(chord)?.name ?? faceOf(chord)
export const markOf = (chord: Chord): KnownIcon | undefined => known(chord)?.mark
export const iconOf = (chord: Chord): KnownIcon | undefined => known(chord)?.icon

/** One key, small enough for a line of them; the others are words. */
export const isCap = (chord: Chord): boolean => chord !== 'space' && !chord.includes('+')

/** Where a Mac has something else than cmd for ctrl. */
const ON_MAC = new Map<Chord, Chord>([
  ['alt+tab', 'cmd+tab'],
  ['alt+f4', 'cmd+q'],
])
/** What to press on a computer with the system `os`. One the person wrote is pressed as they wrote it. */
export function keysOf(chord: Chord, os: string): string[] {
  const mac = os.toLowerCase() === 'macos' && known(chord)
  return (mac ? (ON_MAC.get(chord) ?? chord.replace(/^ctrl\+/, 'cmd+')) : chord).split('+')
}

/** The most a device keeps. */
export const MOST = 32
/** A key by its name, or one that stands for itself. */
const PART = /^([a-z0-9]{1,12}|[^\s\w+])$/

/** What somebody wrote, as a chord: `Ctrl + Shift + T` is `ctrl+shift+t`. Null when it is none. */
export function chordOf(text: string): Chord | null {
  const parts = text
    .toLowerCase()
    .split('+')
    .map((part) => part.trim())
  return parts.length <= 4 && parts.every((part) => PART.test(part)) ? parts.join('+') : null
}

/** What a device kept, without what is none. Null when it kept nothing, or nothing that is a key. */
export function readKeys(kept: unknown): Chord[] | null {
  if (!Array.isArray(kept)) return null
  const good = kept.filter((k): k is string => typeof k === 'string' && chordOf(k) === k)
  return good.length || !kept.length ? [...new Set(good)].slice(0, MOST) : null
}
