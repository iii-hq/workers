/** What a browser tells of a key. */
export type KeyPress = Pick<KeyboardEvent, 'key' | 'code' | 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey'>

/**
 * What a key press sends: keys held together, or the character it writes.
 * Null for a key the device doesn't get. `named` are the keys sent by name.
 */
export function pressed(e: KeyPress, named: Record<string, string>): { keys: string[] } | { text: string } | null {
  const name = named[e.key]
  if (!name && e.key.length !== 1) return null
  const held = [e.metaKey && 'cmd', e.ctrlKey && 'ctrl', e.altKey && 'alt'].filter(Boolean) as string[]
  // Shift alone only writes another character.
  if (!name && held.length === 0) return { text: e.key }
  // The key itself, not what it writes with Alt.
  const plain = /^(?:Key([A-Z])|Digit([0-9]))$/.exec(e.code)
  const key = name ?? (plain?.[1] ?? plain?.[2] ?? e.key).toLowerCase()
  return { keys: [...held, ...(e.shiftKey ? ['shift'] : []), key] }
}
