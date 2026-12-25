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
  sureLabel,
} from '@/lib/merge-button'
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
  /** Why it can't be done now. */
  why?: string | null
  /** Something is on its way; `sending`: this button's own. */
  busy?: boolean
  sending?: boolean
  /** The first click already counts: it opens a dialog that asks. */
  isAskedElsewhere?: boolean
  onConfirm: () => void
}) {
  const second = useSecondClick([name, commit, base, method, does].join(' '))
  const isArmed = !why && second.isArmed(does)
  const full = does === 'merge' ? methodLabel(method) : autoMergeLabel(method)
  const short = does === 'merge' ? full : autoMergeLabel()
  const label = sending
    ? BUSY[does]
    : isArmed
      ? sureLabel(does, commit, base)
      : null
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Button
            size="xs"
            disabled={busy || sending}
            // Not `disabled`: it still has to say why.
            aria-disabled={why ? true : undefined}
            aria-description={why ?? undefined}
            aria-label={label ?? full}
            data-agent-confirm={`${full} ${name}`}
            {...(why
              ? {}
              : isAskedElsewhere
                ? { onClick: onConfirm }
                : second.props(does, onConfirm))}
          >
            {isArmed ? <Check aria-hidden /> : <GitMerge aria-hidden />}
            <span className="grid">
              {/* It may grow under the pointer, and never shrinks away from it. */}
              <span aria-hidden className="invisible col-start-1 row-start-1">
                {short}
              </span>
              <span className="col-start-1 row-start-1 max-w-72 truncate">
                {label ?? short}
              </span>
            </span>
          </Button>
        }
      />
      <TooltipContent className="max-w-72">
        {why ??
          (does === 'merge'
            ? `${full}: commit ${commit.slice(0, 7)} into ${base}`
            : `${full}. ${autoMergeWaits(provider)}`)}
      </TooltipContent>
    </Tooltip>
  )
}
