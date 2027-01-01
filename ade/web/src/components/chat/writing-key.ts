/** The keys of an input method, which don't say what they write. */
const UNNAMED = new Set(['Dead', 'Process', 'Unidentified'])

/** Whether a key puts something into the text: a letter, or a paste. */
export function isWritingKey({
  key,
  altKey,
  ctrlKey,
  metaKey,
  keyCode,
}: Pick<
  KeyboardEvent,
  'key' | 'altKey' | 'ctrlKey' | 'metaKey' | 'keyCode'
>): boolean {
  // AltGr, for @ or {, can read as Ctrl and Alt.
  if (metaKey || (ctrlKey && !altKey)) return key.toLowerCase() === 'v'
  return [...key].length === 1 || UNNAMED.has(key) || keyCode === 229
}
