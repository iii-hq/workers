import type { ComponentProps, ReactElement, ReactNode } from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'

/** An element with a tooltip: the console's, in the form the picker's rows use. */
export function RowTooltip({
  render,
  label,
  children,
  wide = false,
  side,
  align,
}: {
  render: ReactElement
  label: ReactNode
  children?: ReactNode
  /** A sentence rather than a name. */
  wide?: boolean
} & Pick<ComponentProps<typeof TooltipContent>, 'side' | 'align'>) {
  return (
    <Tooltip>
      <TooltipTrigger render={render}>{children}</TooltipTrigger>
      <TooltipContent side={side} align={align}>
        {wide ? <span className="block max-w-56">{label}</span> : label}
      </TooltipContent>
    </Tooltip>
  )
}
