/**
 * Typing from a phone. A soft keyboard only opens for a text field, so the
 * viewport keeps a hidden one, and every edit the keyboard makes there
 * (keys, composition, autocorrect, a pasted line) replays on the desktop as
 * backspaces, Enters and typed text. After each edit the field goes back to
 * the sentinel with the caret at its end.
 */

/**
 * What the hidden field holds between edits: something for a soft
 * keyboard's backspace to erase (an empty field reports no backspace on
 * Android), made of line breaks rather than spaces or letters, so neither
 * autocorrect nor iOS's double-space period sees a word to work on.
 */
export const TYPING_SENTINEL = '\n\n\n\n'

export type KeyboardEdit =
  | { kind: 'press'; keys: string[] }
  | { kind: 'type'; text: string }

/**
 * The one edit between two values of the field, as the desktop replays it:
 * how many characters to erase from its caret, then the text to type there.
 *
 * Whatever follows the first difference is erased and typed again, because
 * the desktop's caret sits at the end of what it was sent: autocorrect
 * turning "helo" into "hello" mid-word is one backspace and "lo". The one
 * exception is a tail of untouched sentinel, which the desktop never got:
 * a letter typed after the keyboard moved the caret into the sentinel is
 * just that letter.
 */
export function diffTyped(
  before: string,
  after: string,
): { erased: number; typed: string } {
  const limit = Math.min(before.length, after.length)
  let head = 0
  while (head < limit && before[head] === after[head]) head++
  let tail = 0
  while (
    tail < limit - head &&
    before.length - 1 - tail < TYPING_SENTINEL.length &&
    before[before.length - 1 - tail] === after[after.length - 1 - tail]
  ) {
    tail++
  }
  return {
    erased: before.length - head - tail,
    typed: after.slice(head, after.length - tail),
  }
}

/** The desktop actions that replay an edit of the field, in order. */
export function typedEdits(before: string, after: string): KeyboardEdit[] {
  const { erased, typed } = diffTyped(before, after)
  const edits: KeyboardEdit[] = []
  for (let i = 0; i < erased; i++) {
    edits.push({ kind: 'press', keys: ['backspace'] })
  }
  typed.split('\n').forEach((line, i) => {
    if (i > 0) edits.push({ kind: 'press', keys: ['enter'] })
    if (line) edits.push({ kind: 'type', text: line })
  })
  return edits
}
