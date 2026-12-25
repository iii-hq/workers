// Copyright (c) 2026 T3 Tools Inc. (MIT, see ade/NOTICE)
// From apps/web/src/components/pullRequest/PullRequestDetailActions.tsx.
import { Check, GitMerge } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import {
  autoMergeLabel,
  autoMergeWaits,
  type MergeStep,
  methodLabel,
  QUEUE_WAITS,
  sureLabel,
} from '@/lib/merge-button'
import { cn } from '@/lib/utils'
import { PressAgain } from './PressAgain'
import { useSecondClick } from './use-second-click'

const BUSY = { merge: 'Merging…', 'turn-on-auto-merge': 'Turning it on…' }

/** Merges a pull request, or lets the service do it, with the second click. */
export function MergeButton({
  does,
  name,
  commit,
  base,
  method,
  provider,
  also,
  queues,
  why,
  busy,
  sending,
  isAskedElsewhere,
  onConfirm,
}: {
  does: MergeStep
  /** The pull request as people know it, with its repository. */
  name: string
  /** What the person sees, whole: it is what goes in. */
  commit: string
  base: string
  method: string
  /** `github`, `gitlab`: they differ in what a push does to auto-merge. */
  provider: string
  /** What it does besides, such as deleting the branch. */
  also?: string
  /** The branch has a merge queue, which it only joins. */
  queues?: boolean
  /** Why it can't be done now. */
  why?: string | null
  /** Something is on its way; `sending`: this button's own. */
  busy?: boolean
  sending?: boolean
  /** The first click already counts: it opens a dialog that asks. */
  isAskedElsewhere?: boolean
  onConfirm: () => void
}) {
  const second = useSecondClick(
    [name, commit, base, method, does, also, queues].join(' '),
  )
  const isArmed = !why && second.isArmed(does)
  const full =
    does === 'turn-on-auto-merge'
      ? autoMergeLabel(method)
      : queues
        ? 'Add to the merge queue'
        : methodLabel(method)
  const short = does === 'merge' ? full : autoMergeLabel()
  const label = sending
    ? BUSY[does]
    : isArmed
      ? sureLabel(does, commit, base, provider, queues)
      : null
  // Everything the click stands for, seen or heard, also while it asks.
  const what = [
    `${full}: ${name}, commit ${commit.slice(0, 7)} into ${base}.`,
    also && `It also does this: ${also}.`,
    does === 'turn-on-auto-merge' && autoMergeWaits(provider),
    does === 'merge' && queues && QUEUE_WAITS,
  ]
    .filter(Boolean)
    .join(' ')
  const dim = why ? 'opacity-50' : undefined
  return (
    <>
      <Tooltip>
        <TooltipTrigger
          render={
            <Button
              size="xs"
              variant={why ? 'secondary' : 'default'}
              disabled={busy || sending}
              // Or the focus is gone, also when it is refused.
              focusableWhenDisabled
              // Not `disabled`: it still has to say why.
              aria-disabled={why || busy || sending ? true : undefined}
              aria-description={why ?? what}
              aria-label={label ?? full}
              data-agent-confirm={`${full} ${name}`}
              {...(why
                ? {}
                : isAskedElsewhere
                  ? { onClick: onConfirm }
                  : second.props(does, onConfirm))}
            >
              {isArmed ? (
                <Check aria-hidden />
              ) : (
                <GitMerge aria-hidden className={dim} />
              )}
              <span className={cn('grid', dim)}>
                {/* It may grow under the pointer, and never shrinks away from it. */}
                <span aria-hidden className="invisible col-start-1 row-start-1">
                  {short}
                </span>
                <span className="col-start-1 row-start-1 max-w-64 truncate">
                  {label ?? short}
                </span>
              </span>
            </Button>
          }
        />
        <TooltipContent className="max-w-72">{why ?? what}</TooltipContent>
      </Tooltip>
      <PressAgain isArmed={isArmed} />
    </>
  )
}
