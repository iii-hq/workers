import type { ReactNode } from 'react'
import { cn } from '@/lib/utils'

/**
 * The app's one floating note: under the menu bar, over the workspace, so
 * nothing moves when it comes and goes. `urgent` is heard at once, the rest
 * when the person is done listening. Keep it mounted and only change what is
 * in it, or its first words may not be heard: without any it draws nothing.
 * What a page itself has to say is a `StatusPanel`, in its place.
 */
export function FloatingNotice({
  urgent = false,
  actions,
  children,
}: {
  urgent?: boolean
  /** Buttons at the end. A note without them lets every click through. */
  actions?: ReactNode
  children: ReactNode
}) {
  return (
    <div
      role={urgent ? 'alert' : 'status'}
      aria-live={urgent ? 'assertive' : 'polite'}
      className={cn(
        'fixed top-14 left-1/2 z-50 flex w-max max-w-[min(32rem,calc(100vw-2rem))] -translate-x-1/2 flex-wrap items-center justify-between gap-3',
        children &&
          'rounded-lg bg-popover px-4 py-3 font-inter text-sm text-popover-foreground shadow-md ring-1 ring-popover-edge',
        !actions && 'pointer-events-none',
      )}
    >
      {children}
      {actions ? <div className="flex gap-2">{actions}</div> : null}
    </div>
  )
}
