/** The written text and what stood there before, so that Undo steps back. */

export interface Versions {
  text: string
  /** The oldest first. */
  earlier: readonly string[]
}

export const NOTHING: Versions = { text: '', earlier: [] }

/** A new version was written. Whatever stood there, changed by hand or not, can come back. */
export function written({ text: before, earlier }: Versions, text: string): Versions {
  if (before === text) return { text, earlier }
  return { text, earlier: before.trim() ? [...earlier, before] : earlier }
}

export function stepBack(current: Versions): Versions {
  const text = current.earlier.at(-1)
  return text === undefined ? current : { text, earlier: current.earlier.slice(0, -1) }
}
