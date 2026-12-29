import type { ReactNode } from 'react'
import { cn } from '@/lib/utils'

/** The small grey word over a column. */
export function PickerHeading({
  children,
  className,
}: {
  children: ReactNode
  className?: string
}) {
  return (
    <div
      className={cn(
        'flex h-7 shrink-0 items-center gap-1 px-2 text-xs text-ink-faint',
        className,
      )}
    >
      {children}
    </div>
  )
}
