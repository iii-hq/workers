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
  AUTO_MERGE_WAITS,
  autoMergeLabel,
  methodLabel,
} from '@/lib/merge-button'
import { useSecondClick } from './use-second-click'

const WORDS = {
  merge: { sure: 'Confirm merge?', busy: 'Merging…' },
  'turn-on-auto-merge': { sure: 'Confirm auto-merge?', busy: 'Turning it on…' },
}

/** Merges a pull request, or lets the service do it, with the second click. */
export function MergeButton({
  does,
  name,
  commit,
  base,
  method,
  why,
  busy,
  sending,
  onConfirm,
}: {
  does: keyof typeof WORDS
  /** The pull request as people know it, with its repository. */
  name: string
  /** What the person sees, whole: it is what goes in. */
  commit: string
  base: string
  method: string
  /** Why it can't be done now. */
  why?: string | null
  /** Something is on its way; `sending`: this button's own. */
  busy?: boolean
  sending?: boolean
  onConfirm: () => void
}) {
  const second = useSecondClick([name, commit, base, method, does].join(' '))
  const isArmed = !why && second.isArmed(does)
  const { sure, busy: isSent } = WORDS[does]
  const full = does === 'merge' ? methodLabel(method) : autoMergeLabel(method)
  const short = does === 'merge' ? full : autoMergeLabel()
  const label = sending ? isSent : isArmed ? sure : null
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
            {...(why ? {} : second.props(does, onConfirm))}
          >
            {isArmed ? <Check aria-hidden /> : <GitMerge aria-hidden />}
            <span className="grid">
              {/* Keeps its width while the words change under the pointer. */}
              {[short, sure].map((words) => (
                <span
                  key={words}
                  aria-hidden
                  className="invisible col-start-1 row-start-1"
                >
                  {words}
                </span>
              ))}
              <span className="col-start-1 row-start-1">{label ?? short}</span>
            </span>
          </Button>
        }
      />
      <TooltipContent className="max-w-72">
        {why ??
          (does === 'merge'
            ? `${full}: commit ${commit.slice(0, 7)} into ${base}`
            : `${full}. ${AUTO_MERGE_WAITS}`)}
      </TooltipContent>
    </Tooltip>
  )
}
