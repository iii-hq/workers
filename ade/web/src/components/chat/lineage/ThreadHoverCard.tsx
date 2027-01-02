/**
 * From T3 Code (apps/web/src/components/ThreadHoverCard.tsx at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the console's tooltip and tokens.
 */
import type { ReactElement, ReactNode } from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'

/** A chat's card beside `children` while the pointer or the keyboard is on it. */
export function ThreadHoverCardTrigger({
  card,
  children,
}: {
  card: ReactNode
  children: ReactElement
}) {
  return (
    <Tooltip>
      <TooltipTrigger delay={200} render={children} />
      <TooltipContent side="left" data-thread-hover-card="">
        {card}
      </TooltipContent>
    </Tooltip>
  )
}

export function ThreadHoverCard({
  title,
  children,
  footer,
}: {
  title: string
  children: ReactNode
  footer?: ReactNode
}) {
  return (
    <div className="flex w-64 min-w-0 flex-col gap-2 py-1 text-left">
      <div className="min-w-0 truncate text-xs font-medium text-ink" dir="auto">
        {title}
      </div>
      {children}
      {footer ? <div className="text-meta text-ink-faint">{footer}</div> : null}
    </div>
  )
}
