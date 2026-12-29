import { type ReactNode, useEffect, useRef } from 'react'
import { Progress } from '@/components/shadcn/progress'
import { cn } from '@/lib/utils'

/** The part of the dialog between its title and its buttons. */
export function Scrolled({
  label,
  children,
}: {
  label: string
  children: ReactNode
}) {
  return (
    // Its tab stop lets a keyboard scroll it (Safari focuses no scroll container itself).
    <section
      aria-label={label}
      // biome-ignore lint/a11y/noNoninteractiveTabindex: all of it has to be readable by keyboard
      tabIndex={0}
      className="@container min-h-0 flex-1 overflow-y-auto overscroll-contain px-5 pb-4 focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:ring-inset focus-visible:outline-none"
    >
      {children}
    </section>
  )
}

/**
 * A step's buttons. The one just used goes with its step, and the focus with
 * it: it stays in the dialog then, so the keyboard and a screen reader go on.
 */
export function Actions({
  ruled = true,
  children,
}: {
  ruled?: boolean
  children: ReactNode
}) {
  const own = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (document.activeElement === document.body)
      own.current?.closest<HTMLElement>('[role=dialog]')?.focus()
  })
  return (
    <div
      ref={own}
      className={cn(
        'flex shrink-0 flex-wrap justify-end gap-2 px-5 py-4',
        ruled && 'border-t border-border',
      )}
    >
      {children}
    </div>
  )
}

/** `value`: how much of it is done, in percent, where that is known. */
export function Waiting({
  value = null,
  aside,
  children,
}: {
  value?: number | null
  aside?: ReactNode
  children: string
}) {
  return (
    <div className="flex flex-col gap-3 py-4">
      <p className="flex flex-wrap justify-between gap-x-4 text-sm text-ink">
        <span role="status">{children}</span>
        {aside ? (
          <span className="text-ink-faint tabular-nums">{aside}</span>
        ) : null}
      </p>
      <Progress aria-label={children} value={value} />
    </div>
  )
}
