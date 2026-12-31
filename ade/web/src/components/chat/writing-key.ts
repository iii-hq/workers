/** The keys of an input method, which don't say what they write. */
const UNNAMED = new Set(['Dead', 'Process', 'Unidentified'])

/** Whether a key puts something into the text: a letter, or a paste. */
export function isWritingKey({
  key,
  ctrlKey,
  metaKey,
  keyCode,
}: Pick<KeyboardEvent, 'key' | 'ctrlKey' | 'metaKey' | 'keyCode'>): boolean {
  if (ctrlKey || metaKey) return key.toLowerCase() === 'v'
  return [...key].length === 1 || UNNAMED.has(key) || keyCode === 229
}
