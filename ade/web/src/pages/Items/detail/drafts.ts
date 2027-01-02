import type { ItemAction } from '../types'
import { dropEdit, editSent } from './edits'
import {
  changeDrafts,
  dropAnswer,
  readDrafts,
  setAnswer,
  useDrafts,
  withoutHistory,
} from './files/review-drafts'
import type { From } from './open-writes'
import { saidWith } from './said-since'

/** Comments, reviews and answers that were begun, one store with the code's. */
export const COMMENT = ':comment'
export const REVIEW = ':review'

/** `name` is one of those above, or the id of a thread. */
export function useDraft(
  key: string,
  name: string,
): [string, (text: string) => void] {
  const text = useDrafts(key).answers[name] ?? ''
  return [text, (next) => setAnswer(key, name, next)]
}

/** Only what was sent goes: something written meanwhile stays. */
export function clearDraft(key: string, name: string, sent: string): void {
  if ((readDrafts(key).answers[name] ?? '') === sent) dropAnswer(key, name)
}

interface Sent {
  action: ItemAction
  extra: Record<string, unknown>
  about?: string
  from?: From
}

const draftOf = ({ action: { action }, about }: Sent) =>
  about ?? (action === 'review' || action === 'approve' ? REVIEW : COMMENT)

/** Without those on lines. */
const ownWords = ({ action, extra }: Sent) =>
  saidWith(action, extra).find(({ on }) => !on)?.body ?? ''

/** Takes the words of a write out of the drafts, once they are there. */
export function dropSent(key: string, sent: Sent): void {
  if (sent.action.action === 'edit') {
    dropEdit(key, ...editSent(sent.action, sent.extra, sent.about))
    return
  }
  const name = draftOf(sent)
  changeDrafts(key, (drafts) => {
    let { answers, comments } = drafts
    // By their ids: one may have been moved to another line since.
    comments = comments.filter(({ id }) => !sent.from?.comments?.includes(id))
    const own = ownWords(sent)
    const there = answers[name]?.trim() ?? ''
    if (own && there === own) {
      const { [name]: _, ...rest } = answers
      answers = rest
      // Put below something else that was begun (`keepWords`).
    } else if (own && there.endsWith(`\n\n${own}`)) {
      answers = { ...answers, [name]: there.slice(0, -own.length).trimEnd() }
    }
    const next = { ...drafts, answers, comments }
    return own && !answers[name] ? withoutHistory(next, name) : next
  })
}

/**
 * Puts words that were written in a dialog into their box, before the dialog
 * goes or once nobody waits for them. What it began with came from there.
 */
export function keepWords(key: string, sent: Sent): void {
  // Not from a dialog: then they are in their box.
  if (!sent.from?.filled) return
  const body = ownWords(sent)
  const began = ownWords({ ...sent, extra: sent.from.filled })
  // Unchanged, it is still in its box, or has been sent from there.
  if (!body || body === began) return
  const name = draftOf(sent)
  const there = readDrafts(key).answers[name]?.trim() ?? ''
  if (there === body) return
  const isOther = there && there !== began
  setAnswer(key, name, isOther ? `${there}\n\n${body}` : body)
}
