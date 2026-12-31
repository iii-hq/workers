/**
 * The agent picker's button in the composer and the list it opens. On a
 * phone the same button opens a sheet instead of a popover, so its look is
 * here once for both.
 */

import type { ComponentProps } from 'react'
import { PopoverContent, PopoverTrigger } from '@/components/shadcn/popover'
import { Pressable } from './Pressable'

const TRIGGER =
  'composer-agent-trigger inline-flex h-8 min-w-0 items-center gap-1.5 rounded-md px-2 font-inter text-sm text-ink-faint hover:bg-surface-hover hover:text-ink focus-visible:ring-3 focus-visible:outline-none focus-visible:outline-ring'

export function AgentPopoverTrigger(
  props: Omit<ComponentProps<typeof PopoverTrigger>, 'className'>,
) {
  return <PopoverTrigger {...props} className={TRIGGER} />
}

export function AgentSheetTrigger(
  props: Omit<ComponentProps<typeof Pressable>, 'className'>,
) {
  return <Pressable {...props} className={TRIGGER} />
}

/** The list scrolls inside, so the popover itself has no padding. */
export function AgentPopoverContent(
  props: Omit<ComponentProps<typeof PopoverContent>, 'className'>,
) {
  return (
    <PopoverContent
      {...props}
      className="max-h-[min(32rem,var(--available-height))] w-[23rem] max-w-[calc(100vw-2rem)] gap-0 overflow-hidden p-0"
    />
  )
}
