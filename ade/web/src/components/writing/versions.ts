/* What stood in a box before a text was written into it, so that Undo steps
   back through the written ones to the person's own. */

export interface Version {
  text: string
  /** Typed by the person, not written for them. */
  own: boolean
}

/** What goes with the text of a box. It can be kept where the text is. */
export interface History {
  /** The text that was written last, and by which model (`provider::model`). */
  written: { text: string; model: string } | null
  /** What stood there before, the oldest first. */
  earlier: readonly Version[]
}

export const NO_HISTORY: History = { written: null, earlier: [] }

const isBlank = (text: string) => text.trim() === ''

export const isOwn = ({ written }: History, text: string) =>
  written?.text !== text

/** Typing makes a written text the person's own: the written ones before it go. */
export const stepsBack = (history: History, text: string) =>
  isOwn(history, text)
    ? history.earlier.filter((version) => version.own)
    : history.earlier

/** `text` made room for one that was written for the person. */
export function afterWriting(
  history: History,
  text: string,
  written: NonNullable<History['written']>,
): History {
  // The same words stay whose they were.
  if (written.text === text) return history
  const earlier = stepsBack(history, text)
  const now = { text, own: isOwn(history, text) }
  return { written, earlier: isBlank(text) ? earlier : [...earlier, now] }
}

/** One step back. An own text is never dropped: it takes turns with the others. */
export function stepBack(
  history: History,
  text: string,
): { text: string; own: boolean; history: History } | null {
  const steps = stepsBack(history, text)
  const last = steps.at(-1)
  if (!last) return null
  const rest = steps.slice(0, -1)
  const isSwapped = isOwn(history, text) && !isBlank(text)
  return {
    ...last,
    history: {
      written: last.own ? null : { text: last.text, model: '' },
      earlier: isSwapped ? [{ text, own: true }, ...rest] : rest,
    },
  }
}

/** The person's own words last, also when a written text stands there now. */
export const ownWords = (history: History, text: string) =>
  isOwn(history, text)
    ? text
    : (history.earlier.filter((version) => version.own).at(-1)?.text ?? '')
