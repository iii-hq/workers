import { Tooltip as TooltipPrimitive } from '@base-ui/react/tooltip'
import { createContext, type ReactNode, use, useState } from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { cn } from '@/lib/utils'

type Handle = ReturnType<typeof TooltipPrimitive.createHandle<ReactNode>>

const Shared = createContext<Handle | null>(null)

/**
 * One tooltip for everything inside. A list has some 2,000 marks with a hint,
 * and nearly none of them is ever pointed at.
 */
export function SharedHints({ children }: { children: ReactNode }) {
  const [handle] = useState(() => TooltipPrimitive.createHandle<ReactNode>())
  return (
    <Shared value={handle}>
      {children}
      <TooltipPrimitive.Root handle={handle}>
        {({ payload }) => <TooltipContent>{payload}</TooltipContent>}
      </TooltipPrimitive.Root>
    </Shared>
  )
}

/** A word or mark that says more when pointed at. */
export function Hint({
  label,
  className,
  children,
}: {
  label: ReactNode
  className?: string
  children: ReactNode
}) {
  const handle = use(Shared)
  // A row is a button already, so the trigger stays a span.
  const span = <span className={cn('inline-flex', className)} />
  if (handle)
    return (
      <TooltipPrimitive.Trigger handle={handle} payload={label} render={span}>
        {children}
      </TooltipPrimitive.Trigger>
    )
  return (
    <Tooltip>
      <TooltipTrigger render={span}>{children}</TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  )
}
