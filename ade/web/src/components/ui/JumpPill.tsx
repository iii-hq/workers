import type { ComponentProps, ReactNode } from 'react'
import { buttonVariants } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'

// viewport: phone chrome — the sm utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 14px text), not pane layout;
// see viewport-breakpoint-conformance.test.ts.

/**
 * The small round pill that floats over a scrolled list and jumps somewhere
 * in it ("Scroll to end", "action required", "3 new"). It is the page's own
 * colour, a little see-through where the browser can blur what is behind it.
 * 28px on a phone, 24px beside a mouse, with the button's 44px hit area under
 * a finger. `tone="warn"` paints the words in the warning ink for something
 * that blocks the agent. Callers pass layout only; the look lives here.
 */
export function JumpPill({
  icon,
  tone = 'default',
  className,
  children,
  type = 'button',
  onPointerDown,
  ...props
}: ComponentProps<'button'> & {
  icon: ReactNode
  tone?: 'default' | 'warn'
}) {
  return (
    <button
      type={type}
      data-slot="jump-pill"
      data-tone={tone}
      className={cn(
        buttonVariants({ variant: 'ghost', size: 'xs' }),
        "iii-ui-motion-overlay h-7 gap-1.5 rounded-full border-border/60 bg-background text-sm shadow-sm backdrop-blur-lg hover:border-border hover:bg-background supports-backdrop-filter:bg-background/80 sm:h-control-xs sm:text-xs [&_svg:not([class*='size-'])]:size-4",
        tone === 'warn'
          ? 'text-warn hover:text-warn'
          : '[&_svg]:text-ink-faint',
        className,
      )}
      onPointerDown={(event) => {
        // The caret stays where it is: a jump must not end the writing, nor
        // put a phone's keyboard away.
        event.preventDefault()
        onPointerDown?.(event)
      }}
      {...props}
    >
      {icon}
      <span>{children}</span>
    </button>
  )
}
