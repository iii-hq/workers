// Adapted from T3 Code (apps/web/src/components/chat/ThreadDetailsPrRow.tsx).
// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
import { useId } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import type { PullRequestButton as ButtonState } from '@/lib/pull-request-button'

type Acting = Exclude<ButtonState['kind'], 'auto-fix'>

const WORDS: Record<
  Acting,
  { label: string; busy: string; does: string; red?: boolean }
> = {
  resolve: {
    label: 'Resolve',
    busy: 'Preparing…',
    does: 'Write the task to resolve the conflicts into the composer',
    red: true,
  },
  ready: {
    label: 'Ready',
    busy: 'Marking…',
    does: 'Mark this pull request as ready for review',
  },
  fix: {
    label: 'Fix',
    busy: 'Preparing…',
    does: 'Write the task to fix the failing checks into the composer',
    red: true,
  },
  merge: {
    label: 'Merge',
    busy: 'Merge',
    does: 'Merge this pull request. It asks first.',
  },
}

/** The one thing to do next with a pull request, on its row. */
export function PullRequestButton({
  state,
  number,
  busy,
  onAct,
}: {
  state: ButtonState
  number: number
  busy: boolean
  onAct: (kind: Acting) => void
}) {
  const reason = useId()
  if (state.kind === 'auto-fix')
    return (
      <span className="shrink-0 pl-2 text-meta text-ink-faint">
        Auto-fix is on
      </span>
    )
  const { kind } = state
  const { label, busy: busyLabel, does, red } = WORDS[kind]
  const blocked = state.blocked ?? null
  const off = busy || blocked !== null
  return (
    <>
      <Tooltip>
        <TooltipTrigger
          render={
            <Button
              variant={red ? 'destructive' : 'secondary'}
              size="xs"
              className="ml-2"
              aria-label={`${busy ? busyLabel : label} #${number}`}
              // Not `disabled`: it still has to say why.
              aria-disabled={off || undefined}
              aria-busy={busy || undefined}
              aria-describedby={blocked ? reason : undefined}
              onClick={off ? undefined : () => onAct(kind)}
            >
              <span className={blocked ? 'opacity-50' : undefined}>
                {busy ? busyLabel : label}
              </span>
            </Button>
          }
        />
        <TooltipContent side="bottom">{blocked ?? does}</TooltipContent>
      </Tooltip>
      {blocked ? (
        <span id={reason} className="sr-only">
          {blocked}
        </span>
      ) : null}
    </>
  )
}
