/** A shortcut (catalog.json › media.shortcuts) as the system writes it, for the hint of a Button's `keys`. */

/** [name, on a Mac, elsewhere] */
const NAMED: Record<string, [string, string]> = {
  enter: ['↩', 'Enter'],
  space: ['Space', 'Space'],
  backspace: ['⌫', 'Backspace'],
  delete: ['⌦', 'Del'],
  arrowup: ['↑', '↑'],
  arrowdown: ['↓', '↓'],
  arrowleft: ['←', '←'],
  arrowright: ['→', '→'],
  home: ['↖', 'Home'],
  end: ['↘', 'End'],
  pageup: ['⇞', 'PgUp'],
  pagedown: ['⇟', 'PgDn'],
}
const MODIFIERS = { alt: ['⌥', 'Alt+'], shift: ['⇧', 'Shift+'], mod: ['⌘', 'Ctrl+'] }

/** `mod+enter` is ⌘↩ on a Mac and Ctrl+Enter elsewhere; null for what is no key. */
export function keysText(keys: string, mac: boolean): string | null {
  const parts = keys.split('+')
  const key = parts.pop() ?? ''
  const name = NAMED[key]?.[mac ? 0 : 1] ?? (/^[a-z0-9/.,;'[\]=-]$/.test(key) ? key.toUpperCase() : null)
  if (name === null || new Set(parts).size !== parts.length || parts.some((m) => !(m in MODIFIERS))) return null
  const order = mac ? (['alt', 'shift', 'mod'] as const) : (['mod', 'alt', 'shift'] as const)
  return (
    order
      .filter((m) => parts.includes(m))
      .map((m) => MODIFIERS[m][mac ? 0 : 1])
      .join('') + name
  )
}
