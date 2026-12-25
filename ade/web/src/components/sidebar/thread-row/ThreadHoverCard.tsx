/**
 * From T3 Code (apps/web/src/components/ThreadHoverCard.tsx at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the console's tooltip and tokens. The title wraps, as the
 * card is where a long one is read. The card does not open from a mark or a
 * control of the row, which has a tooltip of its own; T3's shared tooltip does
 * that by itself.
 */
import type { ReactElement, ReactNode } from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { textDirection } from '@/lib/text-direction'

/** A rest before the card opens, so crossing the list opens none. */
const OPEN_DELAY_MS = 600

const fromControl = (target: EventTarget | null) =>
  target instanceof Element &&
  target.closest('a, button, [role="img"]') !== null

/** A thread's card beside `render` while the pointer or the keyboard rests on it. */
export function ThreadHoverCardTrigger({
  card,
  disabled = false,
  render,
  children,
}: {
  card: ReactNode
  disabled?: boolean
  render: ReactElement
  children: ReactNode
}) {
  return (
    <Tooltip
      disabled={disabled}
      onOpenChange={(open, details) => {
        // Focus and hover come up from the row's own controls too.
        if (open && fromControl(details.event.target)) details.cancel()
      }}
    >
      <TooltipTrigger
        delay={OPEN_DELAY_MS}
        // A click opens the chat; the card has nothing more to say then.
        closeOnClick
        render={render}
      >
        {children}
      </TooltipTrigger>
      <TooltipContent
        side="right"
        align="start"
        className="max-w-80 text-left whitespace-normal"
      >
        {card}
      </TooltipContent>
    </Tooltip>
  )
}

export function ThreadHoverCard({
  title,
  children,
}: {
  title: string
  children: ReactNode
}) {
  return (
    <div
      data-thread-hover-card=""
      className="flex min-w-0 max-w-80 flex-col gap-2 py-1 font-inter"
    >
      <div
        className="line-clamp-4 min-w-0 text-xs font-medium break-words text-ink"
        dir={textDirection(title)}
      >
        {title}
      </div>
      <div className="grid gap-1.5 text-xs text-ink-faint">{children}</div>
    </div>
  )
}
