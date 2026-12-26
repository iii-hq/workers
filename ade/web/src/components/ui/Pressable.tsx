import type { ComponentProps } from 'react'
import { type Risky, riskAttribute } from '@/lib/risky'
import { cn } from '@/lib/utils'

/**
 * The one unstyled control: a list row, a whole-card hit area, a tab strip
 * entry, a chip, anything clickable that does not look like a `Button`.
 * It owns only what every control must share (a real `<button>` of type
 * button, the focus ring, the disabled state); the caller paints the rest,
 * preferably with a recipe from `uiClasses`. Anything that looks like a
 * button is `Button` / `IconButton` with a variant and a size instead.
 * Worker pages get it through `@iii-dev/console-ui`.
 *
 * Hand it to a Base UI trigger through `render`, e.g.
 * `<PopoverTrigger render={<Pressable className="…" />}>`.
 */
export function Pressable({
  className,
  type = 'button',
  risky,
  ...props
}: ComponentProps<'button'> & { risky?: Risky }) {
  return (
    <button
      type={type}
      data-slot="pressable"
      {...riskAttribute(risky)}
      className={cn(
        'outline-none focus-visible:ring-3 focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-50',
        className,
      )}
      {...props}
    />
  )
}
