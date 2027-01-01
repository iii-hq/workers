import type { ComponentProps } from 'react'
import { Button } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'

// viewport: phone chrome — 48px under a thumb, the form's 36px beside a
// pointer; see viewport-breakpoint-conformance.test.ts.

/**
 * The button that answers what a screen asks: as high as a phone's own, in
 * 16px words. `aria-disabled` dims it while a press on it does not count yet.
 * Callers pass layout only.
 */
export function ThumbButton({
  className,
  ...props
}: Omit<ComponentProps<typeof Button>, 'size'>) {
  return (
    <Button
      size="touch"
      className={cn(
        'h-12 rounded-xl px-2 text-base font-semibold aria-disabled:opacity-60 sm:h-control-lg sm:rounded-lg sm:px-4 sm:text-sm',
        className,
      )}
      {...props}
    />
  )
}
