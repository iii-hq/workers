import type { Attachment } from '@/types/chat'
import { isDraftIn, isLetter } from './unsent-elsewhere'

const holds = (text: string, part: string) =>
  isDraftIn({ text: part, files: [] }, { text, files: [] })

/**
 * One text out of what both browsers made of `before`: what is `here`, and
 * what is `there`. Nothing that was written is left out; theirs comes first.
 */
export function joinTexts(before: string, here: string, there: string): string {
  // Emptied there, or never known there: no telling, so it stays.
  if (!there.trim()) return here
  // Sent or deleted here: only what they wrote around it is left.
  const mine = before.trim()
  if (!here.trim() && mine && holds(there, before)) {
    const all = there.trim()
    const isInFront = all.startsWith(mine) && !isLetter(all[mine.length])
    return isInFront
      ? all.slice(mine.length).trim()
      : all.slice(0, -mine.length).trim()
  }
  if (here === before || holds(there, here)) return there
  if (there === before || holds(here, there)) return here
  // Only the end typed here is new.
  if (before.trim() && here.startsWith(before))
    return there + here.slice(before.length)
  return `${there}\n\n${here}`
}

/**
 * The same for the files. `before` holds the ids of the stored ones that both
 * had; what was taken out here since stays out, and what was attached here,
 * stored yet or not, stays in.
 */
export function joinFiles(
  before: readonly string[],
  here: readonly Attachment[],
  there: readonly Attachment[],
): Attachment[] {
  const idsHere = new Set(here.map((a) => a.attachmentId))
  const idsThere = new Set(there.map((a) => a.attachmentId))
  return [
    ...there.filter(
      ({ attachmentId: id }) => !id || idsHere.has(id) || !before.includes(id),
    ),
    ...here.filter(
      ({ attachmentId: id }) =>
        !id || (!before.includes(id) && !idsThere.has(id)),
    ),
  ]
}
