/**
 * The question before "Merge when ready". One at a time for the whole panel,
 * and what it says never changes while it is open: a second click, or a
 * slower answer about another pull request, must not swap what is confirmed.
 */
import { type ReactNode, useRef, useState } from 'react'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import type { GhRunner, PullRequestRef } from '@/lib/chat-aside'
import { errText } from '@/lib/errors'
import {
  type MergeSubject,
  mergeQuestion,
  mergeWhenReady,
  readMergeSubject,
} from '@/lib/merge-when-ready'

export function useMergeWhenReady(onMerged: () => void): {
  /** Opens the question; answers why there is none to ask, else null. */
  ask: (gh: GhRunner, pr: PullRequestRef) => Promise<string | null>
  dialog: ReactNode
} {
  const [asked, setAsked] = useState<{
    gh: GhRunner
    pr: PullRequestRef
    subject: MergeSubject
  } | null>(null)
  // From the click until the question is closed.
  const underWay = useRef(false)

  const ask = async (gh: GhRunner, pr: PullRequestRef) => {
    if (underWay.current) return null
    underWay.current = true
    const subject = await readMergeSubject(gh, pr).catch((err: unknown) => ({
      problem: `Couldn't read how it stands: ${errText(err)}`,
    }))
    if ('problem' in subject) {
      underWay.current = false
      return subject.problem
    }
    setAsked({ gh, pr, subject })
    return null
  }

  const question = asked && mergeQuestion(asked.pr, asked.subject)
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
      confirmLabel="Merge when ready"
      busyLabel="Telling GitHub…"
      // It stays open until GitHub has answered, so a refusal is seen.
      onConfirm={async () => {
        if (!asked) return
        const { gh, pr, subject } = asked
        const error = await mergeWhenReady(gh, pr, subject)
        if (error) throw new Error(error)
        onMerged()
      }}
    />
  )
  return { ask, dialog }
}
