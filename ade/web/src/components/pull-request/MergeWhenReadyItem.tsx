// Copyright (c) 2026 T3 Tools Inc. (MIT, see ade/NOTICE)
// From apps/web/src/components/pullRequest/PullRequestActionsMenu.tsx.
import { type MouseEvent, useId, useRef } from 'react'
import { DropdownMenuCheckboxItem } from '@/components/ui/DropdownMenu'
import type { PullRequestRow } from '@/lib/chat-aside'
import { mergeQuestion } from '@/lib/merge-when-ready'
import { PressAgain } from './PressAgain'
import { SOONEST_MS, useSecondClick } from './use-second-click'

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
      : pr.isOld || (!pr.merge && !pr.autoMerge)
        ? (problem ?? 'reading…')
        : null
  const asks = pr.merge && !pr.autoMerge ? mergeQuestion(pr, pr.merge) : null
  const second = useSecondClick(
    [pr.repo, pr.number, pr.merge?.head, asks?.question].join(' '),
  )
  // Until then a click is still about the question. When somebody else turned
  // it on since, that was the yes to it, and must not turn it off.
  const answersUntil = useRef(0)
  const { onClick: ask, ...props } = second.props('merge', onTurnOn)
  const onClick = (event: MouseEvent<HTMLElement>) => {
    const now = Date.now()
    if (asks) {
      ask(event)
      answersUntil.current = now + ANSWERS_MS
    } else if (event.detail > 1 || now < answersUntil.current)
      // Nor the second half of a double click, or of two quick presses.
      answersUntil.current = now + SOONEST_MS
    else onTurnOff()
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
        closeOnClick={armed !== null}
        {...props}
        onClick={onClick}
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
