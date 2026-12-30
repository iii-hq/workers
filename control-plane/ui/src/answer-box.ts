/**
 * What is in the answer box of a message: one text. The agent's draft or a suggested sentence takes the place of the
 * other, never of what the person wrote or edited: that only goes when the person says so. Free of React.
 */

import { isAnswered } from './model-messages'
import type { ThreadAnswer } from './types'

export interface AnswerText {
  text: string
  /** The text as it was put there for the person; null when they wrote it. */
  given: string | null
  /** The agent wrote what was put there. */
  agent: boolean
}

export const EMPTY: AnswerText = { text: '', given: null, agent: false }

export function give(text: string, agent: boolean): AnswerText {
  return { text, given: text, agent }
}

export function type(box: AnswerText, text: string): AnswerText {
  return text === '' ? EMPTY : { ...box, text }
}

/** The person wrote or edited what is there. */
export function isOwn(box: AnswerText): boolean {
  return box.text.trim() !== '' && box.text !== box.given
}

/** The draft that answers what waits now: none once we had the last word, or when it is what we said. */
export function openDraft(t: Pick<ThreadAnswer, 'item_id' | 'draft' | 'draft_state' | 'messages'>): string | null {
  if (!t.item_id || t.draft_state !== 'ready' || !t.draft || isAnswered(t.messages)) return null
  const draft = t.draft.trim()
  return t.messages.some((m) => m.role !== 'contact' && m.text.trim() === draft) ? null : t.draft
}

/** The agent's draft went from `before` to `draft`: the box follows it, unless what is there is somebody else's. */
export function follow(box: AnswerText, before: string | null, draft: string | null): AnswerText {
  if (box.text.trim() !== '' && (box.text !== box.given || box.text !== before)) return box
  return draft ? give(draft, true) : box.text === '' ? box : EMPTY
}

/** What the person wrote, by conversation: it is there when they come back to it. */
const written = new Map<string, AnswerText>()

export function writtenIn(threadId: string): AnswerText {
  return written.get(threadId) ?? EMPTY
}

export function keepWritten(threadId: string, box: AnswerText): void {
  if (isOwn(box)) written.set(threadId, box)
  else written.delete(threadId)
}
