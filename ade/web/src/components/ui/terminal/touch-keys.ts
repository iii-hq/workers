/**
 * The keys a phone's keyboard doesn't have. The list and the one-shot Ctrl and
 * Alt are T3 Code's (`apps/mobile/src/features/terminal`), without its Paste,
 * since the terminal never reads the clipboard, and without its Clear.
 */

export type TouchModifier = 'ctrl' | 'alt'

export type TouchKey =
  | { id: string; label: string; name: string; modifier: TouchModifier }
  | { id: string; label: string; name: string; press: TerminalKey }
  | { id: string; label: string; name: string; text: string }

/** A key as a hardware keyboard would report it. */
export interface TerminalKey {
  key: string
  code: string
  ctrlKey?: boolean
  altKey?: boolean
}

export const TOUCH_KEYS: readonly TouchKey[] = [
  key('esc', 'esc', 'Escape', 'Escape'),
  { id: 'ctrl', label: 'ctrl', name: 'Control', modifier: 'ctrl' },
  { id: 'alt', label: 'alt', name: 'Alt', modifier: 'alt' },
  key('tab', 'tab', 'Tab', 'Tab'),
  // On its own as well: some keyboards hand over whole words only, so that a C
  // after Ctrl doesn't come by itself.
  {
    id: 'interrupt',
    label: '^C',
    name: 'Interrupt',
    press: { key: 'c', code: 'KeyC', ctrlKey: true },
  },
  key('up', '↑', 'Up', 'ArrowUp'),
  key('down', '↓', 'Down', 'ArrowDown'),
  key('left', '←', 'Left', 'ArrowLeft'),
  key('right', '→', 'Right', 'ArrowRight'),
  { id: 'tilde', label: '~', name: 'Tilde', text: '~' },
  { id: 'pipe', label: '|', name: 'Pipe', text: '|' },
  { id: 'slash', label: '/', name: 'Slash', text: '/' },
  { id: 'dash', label: '-', name: 'Dash', text: '-' },
]

function key(id: string, label: string, name: string, code: string): TouchKey {
  return { id, label, name, press: { key: code, code } }
}

const CTRL_PUNCTUATION: Record<string, string> = {
  '@': '\x00',
  '[': '\x1b',
  '\\': '\x1c',
  ']': '\x1d',
  '^': '\x1e',
  _: '\x1f',
  '?': '\x7f',
}

/**
 * What one typed character is with the modifier. A word, which a keyboard's
 * suggestion or a paste brings, stays as it is.
 */
export function withModifier(data: string, modifier: TouchModifier): string {
  if ([...data].length !== 1 || data < ' ') return data
  if (modifier === 'alt') return `\x1b${data}`
  const letter = data.toLowerCase()
  if (letter >= 'a' && letter <= 'z') {
    return String.fromCharCode(letter.charCodeAt(0) - 96)
  }
  return CTRL_PUNCTUATION[data] ?? data
}
