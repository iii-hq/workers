// Copyright (c) 2026 T3 Tools Inc. (MIT, see ade/NOTICE)
// From apps/web/src/components/pullRequest/PullRequestActionsMenu.tsx.
import { useId, useRef } from 'react'
import { DropdownMenuCheckboxItem } from '@/components/ui/DropdownMenu'
import type { PullRequestRow } from '@/lib/chat-aside'
import { mergeQuestion } from '@/lib/merge-when-ready'
import { PressAgain } from './PressAgain'
import { useSecondClick } from './use-second-click'

/** As long as the question stands. */
const ANSWERS_MS = 3_000

/**
 * "Merge when ready" in a pull request's menu. The first click asks in the
 * item itself, the second one turns it on; turning it off takes one.
 */
export function MergeWhenReadyItem({
  pr,
  canWrite,
  busy,
  problem,
  onTurnOn,
  onTurnOff,
}: {
  pr: PullRequestRow
  canWrite: boolean
  busy: boolean
  /** Why nobody can say how it stands; without one it is being read. */
  problem?: string
  onTurnOn: () => void
  onTurnOff: () => void
}) {
  const reasonId = useId()
  const reason = !canWrite
    ? 'needs gh'
    : pr.state === 'draft'
      ? 'draft'
      : !pr.merge && !pr.autoMerge
        ? (problem ?? 'reading…')
        : null
  const asks = pr.merge && !pr.autoMerge ? mergeQuestion(pr, pr.merge) : null
  const second = useSecondClick(
    [pr.repo, pr.number, pr.merge?.head, asks?.question].join(' '),
  )
  const askedAt = useRef(0)
  const toggle = asks
    ? second.props('merge', onTurnOn)
    : {
        onClick: () => {
          // Somebody else turned it on since the question: this click was the
          // yes to it, and must not turn it off.
          const isAnswer = Date.now() - askedAt.current < ANSWERS_MS
          askedAt.current = 0
          if (!isAnswer) onTurnOff()
        },
      }
  const armed = !reason && second.isArmed('merge') ? asks : null
  return (
    <>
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
        {...toggle}
        onClick={(event) => {
          toggle.onClick(event)
          if (asks) askedAt.current = Date.now()
        }}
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
          <span
            id={reasonId}
            className="ml-auto max-w-36 pl-3 text-meta [overflow-wrap:anywhere]"
          >
            {reason}
          </span>
        ) : null}
      </DropdownMenuCheckboxItem>
      <PressAgain isArmed={armed !== null} />
    </>
  )
}
