/**
 * Typing into the live view goes through a hidden text field, so that the
 * browser itself works out the characters: `@` behind Option or AltGr, an
 * accent out of two keys, a word out of an input method, and whatever a
 * phone's keyboard sends. What an edit of that field means for the page:
 */
export type Typed = { text: string } | { key: 'Backspace' | 'Enter' }

/** One finished edit, by its `InputEvent`. The rest (undo, "delete the word"
 * and the like) only touches the field, which is empty for the person. */
export function typedByInput(inputType: string, data: string | null): Typed[] {
  if (inputType === 'insertLineBreak' || inputType === 'insertParagraph') return [{ key: 'Enter' }]
  if (inputType === 'deleteContentBackward') return [{ key: 'Backspace' }]
  if (!inputType.startsWith('insert') || !data) return []
  return data.split('\n').flatMap((line, i): Typed[] => [
    ...(i > 0 ? [{ key: 'Enter' } as const] : []),
    ...(line ? [{ text: line }] : []),
  ])
}

/** What changed in a word that is still being composed. A phone composes
 * every word, so waiting for its end would show nothing until the space. */
export function typedByComposition(before: string, after: string): Typed[] {
  const [had, has] = [[...before], [...after]]
  let same = 0
  while (same < had.length && had[same] === has[same]) same++
  const text = has.slice(same).join('')
  return [...had.slice(same).map((): Typed => ({ key: 'Backspace' })), ...(text ? [{ text }] : [])]
}

/** Sends typed text and keys so that none overtakes what it follows: a corrected
 * word is Backspaces and then its letters. A key waits only for the text before
 * it, not for other keys, so a held key keeps its pace. */
export function inTypedOrder(run: (send: () => Promise<void>) => Promise<void>) {
  let text = Promise.resolve()
  let all = Promise.resolve()
  return {
    text(send: () => Promise<void>) {
      text = all.then(() => run(send))
      all = text
    },
    key(send: () => Promise<void>) {
      const before = all
      const sent = text.then(() => run(send))
      all = sent.then(() => before)
    },
  }
}
