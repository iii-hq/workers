import type { IconComponent } from '@iii-workers/icons'
import type { ComponentProps, ReactNode } from 'react'
import { cn } from '@/lib/utils'

/**
 * A line at the top of the composer's card: what was turned away, the queued
 * message being edited, a send that waits, where a drop lands.
 */
export function ComposerLine({
  icon: Icon,
  iconClassName,
  action,
  children,
  ...props
}: Omit<ComponentProps<'div'>, 'className'> & {
  icon: IconComponent
  iconClassName?: string
  action?: ReactNode
}) {
  return (
    <div
      className="flex min-h-11 items-center gap-2.5 border-b border-edge pr-1 pl-4 font-inter text-sm leading-5 text-ink"
      {...props}
    >
      <Icon
        aria-hidden
        className={cn('size-4 shrink-0 text-ink-faint', iconClassName)}
      />
      <p className="min-w-0 flex-1 py-2.5 text-pretty">{children}</p>
      {action}
    </div>
  )
}
