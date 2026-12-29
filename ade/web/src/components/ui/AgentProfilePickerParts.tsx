import type { ComponentProps } from 'react'
import { PopoverContent } from '@/components/shadcn/popover'
import { cn } from '@/lib/utils'

export function AgentProfilePickerContent({
  className,
  ...props
}: Omit<ComponentProps<typeof PopoverContent>, 'className'> & {
  className?: string
}) {
  return <PopoverContent {...props} className={cn('gap-0 p-0', className)} />
}
