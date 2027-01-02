import type { ComponentProps } from 'react'
import {
  DialogContent,
  DialogDescription,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { cn } from '@/lib/utils'
import { Skeleton } from './Skeleton'

export function ImportDialogContent(
  props: Omit<ComponentProps<typeof DialogContent>, 'className'>,
) {
  return (
    <DialogContent
      {...props}
      className="flex h-[min(720px,calc(100dvh-2rem))] w-[calc(100%-2rem)] max-w-250 [--dialog-max-width:1000px] flex-col gap-0 overflow-hidden p-0"
    />
  )
}

export function ImportDialogTitle(
  props: Omit<ComponentProps<typeof DialogTitle>, 'className'>,
) {
  return (
    <DialogTitle
      {...props}
      className="font-inter text-base font-semibold tracking-[-0.01em] text-ink"
    />
  )
}

export function ImportDialogDescription(
  props: Omit<ComponentProps<typeof DialogDescription>, 'className'>,
) {
  return (
    <DialogDescription
      {...props}
      className="mt-1 font-inter text-sm text-ink-faint"
    />
  )
}

/** The import list and preview use smaller corners on their placeholders. */
export function ImportSkeleton({
  faint = false,
  className,
  ...props
}: ComponentProps<typeof Skeleton> & { faint?: boolean }) {
  return (
    <Skeleton
      {...props}
      className={cn('rounded-sm', faint && 'opacity-70', className)}
    />
  )
}
