/** What the agent asked in the last round. Nobody may lose sight of it before it is answered. */

import type { Drawing, Note, Round } from './api'
import { isBlank } from './words'

/** The last round there is something to say of. */
export const newestRound = (drawing: Drawing | null): Round | undefined => drawing?.rounds.find((r) => !isBlank(r))

/** Nothing comes to it any more: it is done, or stopped where it was as another agent got the canvas. */
export const isOver = (round: Round | undefined): boolean => round?.status === 'done' || round?.status === 'stopped'

/** The round whose questions still wait: the last one, once it is over and until notes are sent again. */
export function askingRound(drawing: Drawing | null): number | null {
  const last = newestRound(drawing)
  return last?.notes && isOver(last) ? last.round : null
}

/** With another one its round is read again: a note answers a question, or the agent puts it otherwise once it is over. */
export const versionOf = (drawing: Drawing | null): string =>
  [drawing?.head.updatedAt, ...(drawing?.drafts ?? []).flatMap((note) => note.replyTo ?? [])].join(' ')

/**
 * What an answer is written to: the question as its note has it now, on its way or in the round that was `read`; as it
 * was when the answer was begun while that note isn't here. Undefined: the agent asks it no more.
 */
export function askedNow(
  writing: { replyTo: string | null; asked: string | null } | null,
  drawing: Drawing | null,
  read: readonly Note[] = [],
): string | null | undefined {
  if (!writing?.replyTo) return null
  const all = [...(drawing?.drawing?.notes ?? []), ...(drawing?.waiting?.notes ?? []), ...read]
  const note = all.find((one) => one.id === writing.replyTo)
  return note ? (note.question ?? undefined) : writing.asked
}

/** The ones nobody answered. A note that answers one is known here before the round is read again. */
export const questionsOf = (notes: readonly Note[], drafts: readonly Note[]): readonly Note[] =>
  notes.filter((note) => note.state === 'asked' && note.question && !drafts.some((one) => one.replyTo === note.id))
