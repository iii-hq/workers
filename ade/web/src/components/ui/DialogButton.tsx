import type { ComponentProps } from 'react'
import { Button } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'

/**
 * The one button a dialog's actions use, so every dialog's footer looks
 * the same: `secondary` for Cancel / Close, `default` for the primary
 * action, `destructive` for a delete. 36px with a mouse, 44px under a
 * finger, Inter 14px medium.
 */
export function DialogButton({
  variant = 'default',
  className,
  ...props
}: Omit<ComponentProps<typeof Button>, 'size' | 'variant'> & {
  variant?: 'default' | 'secondary' | 'destructive'
}) {
  return (
    <Button
      variant={variant}
      size="lg"
      className={cn('pointer-coarse:h-11', className)}
      {...props}
    />
  )
}
