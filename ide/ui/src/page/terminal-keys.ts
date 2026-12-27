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
  close: { mac: ['Ctrl+Shift+W'], other: ['Alt+Shift+X'] },
  next: 'Ctrl+Alt+]',
  previous: 'Ctrl+Alt+[',
} satisfies Record<string, PageShortcut>

/** The terminal leaves these to the page; every other key is the program's. */
export const TERMINAL_PAGE_SHORTCUTS: readonly PageShortcut[] =
  Object.values(TERMINAL_KEYS)
