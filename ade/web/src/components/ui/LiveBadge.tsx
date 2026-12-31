import type * as React from 'react'
import { part } from '@/lib/parts'
import { cn } from '@/lib/utils'

export interface LiveBadgeProps
  extends Omit<React.HTMLAttributes<HTMLSpanElement>, 'children'> {
  /** Updates arrive as they happen (observers wired), else the page polls. */
  live: boolean
  /** The source can't be reached: amber, whatever `live` says. */
  error?: boolean
  /** The words, when "Live" / "Polling" / "Unreachable" don't fit the page. */
  label?: React.ReactNode
}

/**
 * The one "this page is live" mark for the console and every worker page
 * header: a quiet outlined pill with a green dot haloed in its own tint and
 * the word in 13px Inter. Not live, the dot goes grey and the word says what
 * the page does instead; unreachable, amber. Put what "live" means here in
 * `title`.
 */
export function LiveBadge({
  live,
  error = false,
  label,
  className,
  ...props
}: LiveBadgeProps) {
  const state = error ? 'error' : live ? 'live' : 'idle'
  const words = label ?? (error ? 'Unreachable' : live ? 'Live' : 'Polling')
  return (
    <span
      role="status"
      data-slot="live-badge"
      {...part('live-badge')}
      data-state={state}
      className={cn(
        'inline-flex h-6 shrink-0 items-center gap-1.5 rounded-full border border-border px-2 font-inter text-body font-medium whitespace-nowrap text-muted-foreground',
        className,
      )}
      {...props}
    >
      <span
        aria-hidden
        className={cn(
          'size-1.5 shrink-0 rounded-full',
          state === 'live' && 'bg-ok outline-3 outline-ok-muted',
          state === 'idle' && 'bg-ink-ghost',
          state === 'error' && 'bg-warn outline-3 outline-warn-muted',
        )}
      />
      {words}
    </span>
  )
}
