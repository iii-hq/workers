// Copyright (c) 2026 T3 Tools Inc. (MIT, see ade/NOTICE)
// From apps/web/src/components/pullRequest/PullRequestActionsMenu.tsx.
import { useEffect, useId } from 'react'
import { DropdownMenuCheckboxItem } from '@/components/ui/DropdownMenu'
import type { PullRequestRow } from '@/lib/chat-aside'
import { mergeQuestion } from '@/lib/merge-when-ready'
import { useSecondClick } from './use-second-click'

/**
 * "Merge when ready" in a pull request's menu. The first click asks in the
 * item itself, the second one turns it on; turning it off takes one.
 */
export function MergeWhenReadyItem({
  pr,
  canWrite,
  busy,
  onTurnOn,
  onTurnOff,
  announce,
}: {
  pr: PullRequestRow
  canWrite: boolean
  busy: boolean
  onTurnOn: () => void
  onTurnOff: () => void
  /** Reads the question out: not every screen reader says a new name. */
  announce: (text: string) => void
}) {
  const reasonId = useId()
  const reason = !canWrite
    ? 'needs gh'
    : pr.state === 'draft'
      ? 'draft'
      : !pr.merge && !pr.autoMerge
        ? 'not read yet'
        : null
  const asks = pr.merge && !pr.autoMerge ? mergeQuestion(pr, pr.merge) : null
  const second = useSecondClick(
    [pr.repo, pr.number, pr.merge?.head, asks?.question].join(' '),
  )
  const armed = !reason && second.isArmed('merge') ? asks : null
  const heard = armed && `${armed.question} ${armed.note}`
  useEffect(() => {
    if (heard) announce(`${heard} Press again to confirm.`)
  }, [heard, announce])
  return (
    <DropdownMenuCheckboxItem
      box
      checked={pr.autoMerge}
      disabled={reason !== null || busy}
      aria-label={armed?.question ?? 'Merge when ready'}
      aria-describedby={reason ? reasonId : undefined}
      aria-description={asks?.what}
      // The second click closes the menu. A double click must not: it counts
      // as the first one, and would hide the question.
      closeOnClick={false}
      {...(asks ? second.props('merge', onTurnOn) : { onClick: onTurnOff })}
    >
      {armed ? (
        <span className="flex max-w-72 flex-col [overflow-wrap:anywhere]">
          {armed.question}
          <span className="text-meta">{armed.note}</span>
        </span>
      ) : (
        'Merge when ready'
      )}
      {reason ? (
        <span id={reasonId} className="ml-auto pl-3 text-meta">
          {reason}
        </span>
      ) : null}
    </DropdownMenuCheckboxItem>
  )
}
