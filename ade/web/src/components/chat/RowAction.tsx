import type { ReactNode } from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { TreeItemAction } from '@/components/ui/TreeItemAction'

/** A row's icon button; disabled it still says why. */
export function RowAction({
  label,
  tooltip,
  disabled = false,
  busy = false,
  onClick,
  children,
}: {
  label: string
  tooltip?: string
  disabled?: boolean
  busy?: boolean
  onClick: () => void
  children: ReactNode
}) {
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <TreeItemAction
            aria-label={label}
            aria-disabled={disabled || undefined}
            aria-busy={busy || undefined}
            onClick={disabled ? undefined : onClick}
          >
            {children}
          </TreeItemAction>
        }
      />
      <TooltipContent side="bottom">{tooltip ?? label}</TooltipContent>
    </Tooltip>
  )
}
