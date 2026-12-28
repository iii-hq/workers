/* The commit message and what stood in the field before it, so that Undo
   steps back through the written versions to the person's own text.

   Typing makes a written text the person's own and drops the written
   versions before it. An own text is never dropped: it takes turns with the
   others when it is restored. */

interface Version {
  text: string
  /** Typed or picked by the person, not written for them. */
  own: boolean
}

export interface MessageVersions extends Version {
  /** What stood here before, the oldest first. */
  earlier: readonly Version[]
}

export const NO_MESSAGE: MessageVersions = { text: '', own: true, earlier: [] }

const isBlank = (text: string) => text.trim() === ''

/** The person typed, or picked a text themselves. */
export function typed(current: MessageVersions, text: string): MessageVersions {
  return { text, own: true, earlier: current.earlier.filter((version) => version.own) }
}

/** A message was written for them. */
export function written(current: MessageVersions, text: string): MessageVersions {
  const { text: before, own, earlier } = current
  // The same words again: whose they are stays.
  if (before === text) return current
  return { text, own: false, earlier: isBlank(before) ? earlier : [...earlier, { text: before, own }] }
}

/** One step back. */
export function stepBack(current: MessageVersions): MessageVersions {
  const last = current.earlier.at(-1)
  if (last === undefined) return current
  const rest = current.earlier.slice(0, -1)
  const swap = current.own && !isBlank(current.text)
  return { ...last, earlier: swap ? [{ text: current.text, own: true }, ...rest] : rest }
}
