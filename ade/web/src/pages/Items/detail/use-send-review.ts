import { useQueryClient } from '@tanstack/react-query'
import { threadsKey, useReadThreads } from '../api/queries'
import type { FilesAnswer } from '../types'
import {
  type DraftComment,
  dropComments,
  forDiff,
  readDrafts,
  useDrafts,
} from './files/review-drafts'
import { useItemActions } from './item-actions'
import { lineField, type Step } from './review-steps'

/**
 * Sends the comments on lines that wait, each of them once, wherever that is
 * asked for: the form of a review and the bar below the code share it.
 */
export function useSendReview() {
  const { worker, answer, drafts, run, ask } = useItemActions()
  const { comments } = useDrafts(drafts)
  const queries = useQueryClient()
  const head = answer.item.branch?.head_sha ?? ''
  /** Those that can still go to their lines in the code as it is loaded. */
  const placed = (
    waiting: readonly DraftComment[],
    files: FilesAnswer | undefined,
  ) => forDiff(waiting, { head_sha: head, version: files?.version })
  const queryKey = threadsKey(worker, answer.item.id, head)
  const data = useReadThreads(worker, answer.item.id, head)
  const { ready, old } = placed(comments, data)

  /** False when something went wrong; the rest then stays where it is. */
  const send = async (
    build: (comments: readonly DraftComment[]) => Step[],
    /** Whether the words that go along are still as they were when asked. */
    isStill: () => boolean,
    /** Once all of it is there. */
    onDone: () => void,
  ): Promise<boolean> => {
    const steps = build(ready)
    for (const step of steps) {
      let went = step.sent
      // Read again when it is this window's turn: another one may have sent
      // some of them, also while a question stood here.
      const still = () => {
        if (step === steps.at(-1) && !isStill()) return null
        const now = queries.getQueryData<FilesAnswer>(queryKey)
        const mine = placed(readDrafts(drafts).comments, now).ready.filter(
          ({ id }) => step.sent.includes(id),
        )
        // Another window has sent this review: no second one without them.
        if (step.sent.length > 0 && mine.length === 0) return null
        went = mine.map(({ id }) => id)
        if (mine.length === step.sent.length) return step.extra
        const again = build(mine).find(({ action }) => action === step.action)
        return again?.extra ?? null
      }
      const done = () => {
        dropComments(drafts, went)
        if (step === steps.at(-1)) onDone()
      }
      const { action, extra } = step
      if (action.asks) {
        // The person can change the rest in the dialog: that counts.
        const field = lineField(action)
        const lines = () => {
          const now = still()
          return now && (field ? { [field]: now[field] } : {})
        }
        ask({
          action,
          filled: extra,
          still: lines,
          onDone: done,
          comments: () => went,
        })
        return true
      }
      const { became } = await run(action, still, undefined, done, {
        comments: () => went,
      })
      if (became !== 'done') return false
    }
    return true
  }
  return { ready, old, send }
}
