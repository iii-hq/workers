import * as React from 'react'
import { cn } from '@/lib/utils'

export type StatusVariant = 'info' | 'success' | 'warn' | 'alert'

const variantTone: Record<
  StatusVariant,
  { fill: string; icon: string; headline: string }
> = {
  info: {
    fill: 'bg-card',
    icon: 'text-ink',
    headline: 'text-ink',
  },
  success: {
    fill: 'bg-ok-muted',
    icon: 'text-ok',
    headline: 'text-ok',
  },
  warn: {
    fill: 'bg-warn-muted',
    icon: 'text-warn',
    headline: 'text-warn-strong',
  },
  alert: {
    fill: 'bg-alert-muted',
    icon: 'text-alert',
    headline: 'text-alert-strong',
  },
}

interface StatusPanelProps extends React.HTMLAttributes<HTMLDivElement> {
  variant?: StatusVariant
  icon?: React.ReactNode
  headline: React.ReactNode
  detail?: React.ReactNode
  /** Trailing slot for a retry/dismiss `Button`; never text. */
  action?: React.ReactNode
  /**
   * The colour stays on the icon, on a plain card: for a card people read and
   * choose in, where a tint would make every limit look like an outage.
   */
  quiet?: boolean
  /** Lies over the page, in a corner: lifted off it, and roomier when it is quiet. */
  floating?: boolean
  /** In a `Card` that has more in it: that one draws the fill and the edge. */
  bare?: boolean
  /** Under the words, in line with them: choices, a list, more facts. */
  children?: React.ReactNode
}

/**
 * The one way to show a status with copy: a card (the shadcn Card's 12px
 * radius and 10% ink ring; the card fill for `info`, a tint for the other
 * tones), headline in the status colour, detail in faint ink, an optional
 * action at the end, and what belongs to it underneath. `role` passes through —
 * `alert` for an error the user must see now, `status` for the rest. `floating`
 * is a card in a corner; the one line under the menu bar is a `FloatingNotice`.
 */
export function StatusPanel({
  variant = 'info',
  icon,
  headline,
  detail,
  action,
  quiet = false,
  floating = false,
  bare = false,
  className,
  children,
  ...props
}: StatusPanelProps) {
  const tone = variantTone[variant]
  const words = quiet ? variantTone.info : tone
  // Without the `false` and `null` of what isn't there right now.
  const below = React.Children.toArray(children)
  return (
    <div
      className={cn(
        'flex items-start gap-x-3 px-3.5 py-3 font-inter text-sm',
        !bare && ['rounded-lg ring-1 ring-card-edge', words.fill],
        floating && 'shadow-floating',
        floating && quiet && 'bg-popover p-4 ring-popover-edge',
        className,
      )}
      {...props}
    >
      {icon ? (
        <span aria-hidden className={cn('size-[18px] shrink-0', tone.icon)}>
          {icon}
        </span>
      ) : null}
      <div className="flex min-w-0 flex-1 flex-col gap-2">
        {/* Only the words share their line with the action: what is under them
            has the whole width. */}
        <div className="flex items-start gap-x-3">
          <div className="flex min-w-0 flex-col gap-y-0.5">
            <div
              className={cn(
                'font-inter text-sm font-medium [overflow-wrap:anywhere]',
                words.headline,
              )}
            >
              {headline}
            </div>
            {detail ? (
              <div
                className={cn(
                  'font-inter [overflow-wrap:anywhere]',
                  quiet ? 'text-sm' : 'text-xs',
                  variant === 'success' && !quiet
                    ? 'text-ink'
                    : 'text-ink-faint',
                )}
              >
                {detail}
              </div>
            ) : null}
          </div>
          {action ? (
            <div
              className={cn(
                'ml-auto flex shrink-0 items-center gap-1.5',
                quiet ? 'self-start' : 'self-center',
              )}
            >
              {action}
            </div>
          ) : null}
        </div>
        {below.length > 0 ? (
          <div className="flex flex-col gap-3">{below}</div>
        ) : null}
      </div>
    </div>
  )
}
