import type { ComponentProps, ReactNode } from 'react'
import { buttonVariants } from '@/components/ui/Button'
import { cn } from '@/lib/utils'

/**
 * The pill that floats over a scrolled list and jumps somewhere in
 * it ("latest", "action required", "1 question to answer"). 36px, with a
 * 48px hit area on touch. `tone="warn"` paints the
 * words in the warning ink for something that blocks the agent. Callers
 * pass layout only; the look lives here.
 */
export function JumpPill({
  icon,
  tone = 'default',
  className,
  children,
  type = 'button',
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
        buttonVariants({ variant: 'pill', size: 'sm' }),
        'iii-ui-motion-overlay relative h-9 shrink-0 rounded-full border border-edge pr-3.5 pl-3 font-medium text-sm text-ink shadow-raised',
        // Said for dark too: the button's own dark fill is see-through, and
        // the pill stands on text.
        tone === 'warn'
          ? 'border-attention-edge bg-attention-surface text-attention dark:bg-attention-surface'
          : 'bg-popover dark:bg-popover',
        className,
      )}
      {...props}
    >
      <span
        className="absolute top-1/2 left-1/2 size-[max(100%,3rem)] -translate-1/2 pointer-fine:hidden"
        aria-hidden="true"
      />
      {icon}
      <span>{children}</span>
    </button>
  )
}
