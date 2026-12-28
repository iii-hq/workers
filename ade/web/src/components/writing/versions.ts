/* What stood in a box before a text was written into it, so that Undo steps
   back through the written ones to the person's own. The commit box of the
   IDE keeps its own the same way (`ide/ui/src/page/message-versions.ts`). */

export interface Version {
  text: string
  /** Typed by the person, not written for them. */
  own: boolean
}

/** What stood there before, the oldest first. */
export type Earlier = readonly Version[]

const isBlank = (text: string) => text.trim() === ''

/** Typing makes a written text the person's own: the written ones before it go. */
export const kept = (earlier: Earlier, now: Version): Earlier =>
  now.own ? earlier.filter((version) => version.own) : earlier

/** `now` makes room for a text written for the person. */
export const afterWriting = (earlier: Earlier, now: Version): Earlier =>
  isBlank(now.text) ? earlier : [...earlier, now]

/** One step back. An own text is never dropped: it takes turns with the others. */
export function stepBack(
  earlier: Earlier,
  now: Version,
): { now: Version; earlier: Earlier } | null {
  const last = earlier.at(-1)
  if (!last) return null
  const rest = earlier.slice(0, -1)
  const isSwapped = now.own && !isBlank(now.text)
  return { now: last, earlier: isSwapped ? [now, ...rest] : rest }
}
