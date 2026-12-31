import { Target } from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { useRelativeClock } from '@/hooks/use-relative-clock'
import { type Goal, type GoalWord, presentGoal } from '@/lib/goal'

/**
 * The chat's goal above the composer, as T3 Code shows it at the end of its
 * timeline: how it stands, which turn it is at, and the ways to stop it.
 */
export function GoalLine({
  goal,
  working,
  onChange,
}: {
  goal: Goal
  /** A turn of the chat runs. */
  working: boolean
  /** Absent in a chat this page can't write in. */
  onChange?: (word: GoalWord) => Promise<void>
}) {
  const now = useRelativeClock(goal.status === 'active' ? goal.startedAt : null)
  const [changing, setChanging] = useState(false)
  const { title, facts, line } = presentGoal(goal, working, now)
  const action = (word: GoalWord, label: string) => (
    <Button
      variant="quiet"
      size="xs"
      disabled={changing}
      // Pause becomes Resume in place, and the keyboard stays on it.
      focusableWhenDisabled
      aria-label={`${label} the goal`}
      onClick={() => {
        setChanging(true)
        void onChange?.(word).finally(() => setChanging(false))
      }}
    >
      {label}
    </Button>
  )
  return (
    <div
      data-goal={goal.status}
      className="mb-1 flex min-w-0 items-center gap-1.5 px-1 font-inter text-xs text-ink-faint"
    >
      <Target aria-hidden className="size-4 shrink-0" />
      <Popover>
        <PopoverTrigger
          openOnHover
          render={
            <Button
              variant="quiet"
              size="xs"
              className="-mx-1 min-w-0 shrink"
            />
          }
        >
          <span className="truncate">
            {title} · {facts[0]}
          </span>
        </PopoverTrigger>
        <PopoverContent
          side="top"
          align="start"
          aria-label="Goal"
          className="w-80 max-w-[calc(100vw-2rem)]"
        >
          <p className="max-h-60 overflow-y-auto whitespace-pre-wrap wrap-anywhere">
            {goal.objective}
          </p>
          {line === goal.objective ? null : (
            <p className="wrap-anywhere">{line}</p>
          )}
          <p className="text-xs text-ink-faint">{facts.join(' · ')}</p>
          {goal.found && goal.found !== line ? (
            <p className="text-xs text-ink-faint wrap-anywhere">
              Last check: {goal.found}
            </p>
          ) : null}
        </PopoverContent>
      </Popover>
      {/* What is left of the line; the popover has all of it. */}
      <span className="min-w-0 flex-1 basis-0 truncate">{line}</span>
      {onChange ? (
        <span className="flex shrink-0 items-center">
          {goal.status === 'met'
            ? null
            : goal.status === 'paused'
              ? action('resume', 'Resume')
              : action('pause', 'Pause')}
          {action('clear', 'Clear')}
        </span>
      ) : null}
    </div>
  )
}
