/**
 * The keys a phone's keyboard lacks or hides. The list and the one-shot Ctrl and
 * Alt are T3 Code's (`apps/mobile/src/features/terminal`), without its Paste,
 * since the terminal never reads the clipboard, and without its Clear.
 */

export type TouchModifier = 'ctrl' | 'alt'

export type TouchKey =
  | { id: string; label: string; name: string; modifier: TouchModifier }
  | { id: string; label: string; name: string; press: TerminalKey }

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
  character('tilde', '~', 'Tilde'),
  character('pipe', '|', 'Pipe'),
  character('slash', '/', 'Slash'),
  character('dash', '-', 'Dash'),
]

function key(id: string, label: string, name: string, code: string): TouchKey {
  return { id, label, name, press: { key: code, code } }
}

/** Without a code: where it sits on a keyboard differs. */
function character(id: string, label: string, name: string): TouchKey {
  return { id, label, name, press: { key: label, code: '' } }
}

/** The digits are what a VT220 keyboard, and xterm, send for them. */
const CTRL_OTHERS: Record<string, string> = {
  ' ': '\x00',
  2: '\x00',
  3: '\x1b',
  4: '\x1c',
  5: '\x1d',
  6: '\x1e',
  7: '\x1f',
  8: '\x7f',
  '/': '\x1f',
  '@': '\x00',
  '[': '\x1b',
  '\\': '\x1c',
  ']': '\x1d',
  '^': '\x1e',
  _: '\x1f',
  '?': '\x7f',
}

/**
 * What one typed character is with the modifier; Enter and Backspace count for
 * Alt. A word, which a keyboard's suggestion brings, stays as it is.
 */
export function withModifier(data: string, modifier: TouchModifier): string {
  if ([...data].length !== 1) return data
  if (modifier === 'alt') return `\x1b${data}`
  const letter = data.toLowerCase()
  if (letter >= 'a' && letter <= 'z') {
    return String.fromCharCode(letter.charCodeAt(0) - 96)
  }
  return CTRL_OTHERS[data] ?? data
}
