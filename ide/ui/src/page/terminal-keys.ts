import type { PageShortcut } from '@iii-dev/console-ui'

/* Where T3 Code's and VS Code's keys are free in a browser, they are these. A
   page never sees ⌘T, ⌘N or ⌘W, so new and close have keys of their own, and
   off a Mac Ctrl+D has to reach the shell: it ends its input. There the splits
   are Windows Terminal's. */
export const TERMINAL_KEYS = {
  /** Shows and hides the terminal. */
  toggle: { mac: ['Mod+J', 'Ctrl+`'], other: ['Ctrl+`'] },
  create: 'Ctrl+Shift+`',
  splitRight: { mac: ['Mod+D'], other: ['Alt+Shift+='] },
  splitDown: { mac: ['Mod+Shift+D'], other: ['Alt+Shift+-'] },
  /** Ctrl+F is the shell's (one character on) off a Mac, and vim's (a page on). */
  find: { mac: ['Mod+F'], other: ['Ctrl+Shift+F'] },
  close: { mac: ['Ctrl+Shift+W'], other: ['Alt+Shift+X'] },
  next: 'Ctrl+Alt+]',
  previous: 'Ctrl+Alt+[',
} satisfies Record<string, PageShortcut>

const KEY_CODES: Record<string, string> = {
  '`': 'Backquote',
  '=': 'Equal',
  '-': 'Minus',
  '[': 'BracketLeft',
  ']': 'BracketRight',
}

/**
 * Whether a key is one of the page's, for the page's own xterm: the shared
 * terminal is told (`pageShortcuts`), and a console from before it has nothing
 * to ask.
 */
export function isTerminalPageKey(
  event: Pick<KeyboardEvent, 'key' | 'code' | 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey'>,
  mac = /mac|iphone|ipad/i.test(navigator.platform),
): boolean {
  return TERMINAL_PAGE_SHORTCUTS.flatMap((shortcut) =>
    typeof shortcut === 'string' ? [shortcut] : shortcut[mac ? 'mac' : 'other'],
  ).some((binding) => {
    const names = binding.split('+')
    const key = names.pop() ?? ''
    const has = (name: string) => names.includes(name)
    return (
      // A letter by what it types, so that another layout keeps its own; by its
      // place where it types none (⌥ on a Mac, a Cyrillic layout).
      (/^[a-z]$/i.test(event.key) ? event.key.toUpperCase() === key : event.code === (KEY_CODES[key] ?? `Key${key}`)) &&
      event.metaKey === (has('Mod') && mac) &&
      event.ctrlKey === (has('Ctrl') || (has('Mod') && !mac)) &&
      event.altKey === has('Alt') &&
      event.shiftKey === has('Shift')
    )
  })
}

/** The terminal leaves these to the page; every other key is the program's. */
export const TERMINAL_PAGE_SHORTCUTS: readonly PageShortcut[] =
  Object.values(TERMINAL_KEYS)
