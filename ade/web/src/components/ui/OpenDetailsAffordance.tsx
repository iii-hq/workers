import { ArrowUpRight } from '@iii-workers/icons'
import type * as React from 'react'
import { cn } from '@/lib/utils'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

/** Visual action label for a widget whose surrounding control owns the click.
 Children replace the default "Open details" copy when the destination
 is more specific (a sub-agent card opens the child's chat). */
export type OpenDetailsAffordanceProps = React.HTMLAttributes<HTMLSpanElement>

export function OpenDetailsAffordance({
  className,
  children = 'Open details',
  ...props
}: OpenDetailsAffordanceProps) {
  return (
    <span
      className={cn(
        'inline-flex h-10 shrink-0 items-center justify-center gap-2 rounded-md bg-surface py-2 pr-3 pl-2 font-sans text-base font-medium text-ink sm:h-8 sm:py-1.5 sm:pr-2.5 sm:pl-1.5 sm:text-sm',
        className,
      )}
      {...props}
    >
      <ArrowUpRight aria-hidden className="size-4 h-lh shrink-0" />
      {children}
    </span>
  )
}

/** On a sub-agent's card: it answers the pointer anywhere on the card. */
export function OpenSubagentAffordance(
  props: Omit<OpenDetailsAffordanceProps, 'className'>,
) {
  return (
    <OpenDetailsAffordance
      {...props}
      className="group-hover/subagent:bg-surface-active"
    />
  )
}
