/*
 * The line map's arrows, from T3 Code's `TimelineMinimap.tsx`.
 *
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import { ChevronDown, ChevronUp } from '@iii-workers/icons'
import type { ComponentProps } from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'

const NAVIGATION_PLACEMENT = {
  previous:
    'absolute bottom-[calc(100%+6px)] left-1 z-10 inline-flex -translate-x-1/2',
  next: 'absolute top-[calc(100%+6px)] left-1 z-10 inline-flex -translate-x-1/2',
}

/** The invisible hit target; `TimelineMinimapNavigationIcon` paints it. */
export function TimelineMinimapNavigationButton({
  direction,
  disabled,
  interactive,
  controlProps,
  onClick,
}: {
  direction: 'previous' | 'next'
  disabled: boolean
  interactive: boolean
  controlProps: ComponentProps<'span'>
  onClick: () => void
}) {
  const previous = direction === 'previous'
  const label = previous ? 'Previous turn' : 'Next turn'

  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <span
            {...controlProps}
            className={cn(
              NAVIGATION_PLACEMENT[direction],
              'opacity-0',
              interactive ? 'pointer-events-auto' : 'pointer-events-none',
            )}
          />
        }
      >
        <Pressable
          aria-label={label}
          className="size-5"
          disabled={disabled}
          onClick={onClick}
        />
      </TooltipTrigger>
      <TooltipContent side={previous ? 'top' : 'bottom'}>
        {label}
      </TooltipContent>
    </Tooltip>
  )
}

export function TimelineMinimapNavigationIcon({
  direction,
  disabled,
  hovered,
  focused,
  focusVisible,
}: {
  direction: 'previous' | 'next'
  disabled: boolean
  hovered: boolean
  focused: boolean
  focusVisible: boolean
}) {
  const Icon = direction === 'previous' ? ChevronUp : ChevronDown
  return (
    <span
      aria-hidden="true"
      className={cn(
        NAVIGATION_PLACEMENT[direction],
        'size-5 items-center justify-center rounded-sm text-foreground transition-opacity duration-150 motion-reduce:transition-none',
        focusVisible && 'ring-2 ring-ring ring-inset',
        hovered && !disabled && 'bg-surface-hover',
        hovered || focused ? 'opacity-100' : 'opacity-0',
      )}
      data-minimap-navigation-icon={direction}
    >
      <Icon className={cn('size-4', disabled && 'opacity-50')} />
    </span>
  )
}
