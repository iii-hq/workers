import type { HTMLAttributes } from 'react'
import { Kbd as BaseKbd } from '@/components/shadcn/kbd'
import { cn } from '@/lib/utils'

/**
 * A key cap: the shadcn `Kbd` on the console's keycap elevation
 * (`--shadow-keycap`: the lit edge along the bottom, the drops cast upward),
 * so a cap reads as a key set into the surface rather than a card floating
 * on it. One cap names a key in prose; `KeyCombo` composes a chord out of
 * them. `framed`: a flat box with a hairline, for a list of keys, where the
 * raised cap would make every row stand out.
 */
export function Kbd({
  className,
  framed = false,
  ...props
}: HTMLAttributes<HTMLElement> & { framed?: boolean }) {
  return (
    <BaseKbd
      className={cn(
        'pointer-events-auto text-meta',
        framed
          ? 'h-6 min-w-6 rounded-md border border-border px-1.5 text-foreground'
          : 'h-auto rounded-xs py-px font-mono font-normal text-ink-ghost shadow-keycap',
        className,
      )}
      {...props}
    />
  )
}
