/**
 * The question before "Merge". One at a time for the whole panel, and what it
 * says never changes while it is open: a second click, or a slower answer about
 * another pull request, must not swap what is confirmed.
 */
import { type ReactNode, useRef, useState } from 'react'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import {
  type GhRunner,
  NO_ANSWER,
  NOT_YET,
  type PullRequestRef,
} from '@/lib/chat-aside'
import { errText } from '@/lib/errors'
import {
  type MergeMethod,
  type MergeSubject,
  mergeNow,
  mergeNowQuestion,
  readMergeRules,
  readMergeSubject,
} from '@/lib/merge-when-ready'

/** What was asked about, and which read that was. */
type AskedSubject = MergeSubject & { at: number }

export function useMergeQuestion(
  /** Numbers a read as it begins (`use-read-on-open`). */
  beginRead: () => number,
  /** After a yes, however it ended: how it stands is read again. `problem`:
   * it isn't merged for all we know, and the question is closed. */
  answered: (pr: PullRequestRef, problem?: string) => void,
  /** Why it is no longer right, as the panel sees it since. */
  whyNot: (pr: PullRequestRef, asked: AskedSubject) => string | null,
): {
  /** Opens the question; answers why there is none to ask, else null. */
  ask: (gh: GhRunner, pr: PullRequestRef) => Promise<string | null>
  dialog: ReactNode
  /** The branch turned out to have a merge queue when a merge was asked about. */
  hasQueue: (pr: PullRequestRef, base?: string) => boolean
  /** And that it has none any more. */
  forgetQueue: (pr: PullRequestRef, base: string) => void
} {
  const [queues, setQueues] = useState<ReadonlySet<string>>(new Set())
  const [asked, setAsked] = useState<{
    gh: GhRunner
    pr: PullRequestRef
    subject: AskedSubject
    method: MergeMethod
  } | null>(null)
  // From the click until the question is closed.
  const underWay = useRef(false)

  const noteQueue = (pr: PullRequestRef, base: string, is: boolean) =>
    setQueues((known) => {
      const next = new Set(known)
      if (is) next.add(`${pr.repo}@${base}`)
      else next.delete(`${pr.repo}@${base}`)
      return next
    })

  const ask = async (gh: GhRunner, pr: PullRequestRef) => {
    if (underWay.current) return null
    underWay.current = true
    const at = beginRead()
    const read = await Promise.all([
      readMergeSubject(gh, pr),
      readMergeRules(pr),
    ]).catch((err: unknown) => errText(err))
    if (typeof read === 'string') {
      // Or nothing could be asked again until the page is loaded anew.
      underWay.current = false
      return `Couldn't read how it stands: ${read}`
    }
    const [subject, rules] = read
    if ('problem' in subject || 'problem' in rules || subject.blocked) {
      underWay.current = false
      if ('problem' in subject) return subject.problem
      return 'problem' in rules ? rules.problem : subject.blocked
    }
    noteQueue(pr, subject.base, rules.method === 'queue')
    setAsked({
      gh,
      pr,
      subject: { ...subject, at },
      method: rules.method,
    })
    return null
  }

  const question =
    asked && mergeNowQuestion(asked.pr, asked.subject, asked.method)
  const dialog = (
    <ConfirmDialog
      open={asked !== null}
      onOpenChange={(open) => {
        if (open) return
        setAsked(null)
        underWay.current = false
      }}
      title={question?.title ?? ''}
      description={question?.description}
      blocked={asked && whyNot(asked.pr, asked.subject)}
      confirmLabel="Merge"
      busyLabel="Merging…"
      // It stays open until GitHub has answered, so a refusal is seen.
      onConfirm={async () => {
        if (!asked) return
        const { gh, pr, subject, method } = asked
        const error = await mergeNow(gh, pr, subject, method)
        // GitHub took it, or may have: no "Retry" over a question that is out
        // of date.
        if (error === NO_ANSWER || error === NOT_YET) return answered(pr, error)
        answered(pr)
        if (error) throw new Error(error)
      }}
    />
  )
  return {
    ask,
    dialog,
    hasQueue: (pr, base) => queues.has(`${pr.repo}@${base}`),
    forgetQueue: (pr, base) => noteQueue(pr, base, false),
  }
}
