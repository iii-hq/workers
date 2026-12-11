// Square icon toggle button used by the waterfall and flame-graph
// toolbars. Filled with ink when `active`; outlined otherwise. The
// `label` argument doubles as `aria-label` and as the tooltip text.

import { Tooltip, TooltipContent, TooltipTrigger } from '../ui/shadcn/tooltip'
import { cn } from '../ui/utils'

interface IconToggleButtonProps {
  active: boolean
  onClick: () => void
  label: string
  children: React.ReactNode
}

export function IconToggleButton({
  active,
  onClick,
  label,
  children,
}: IconToggleButtonProps) {
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <button
            type="button"
            onClick={onClick}
            aria-label={label}
            aria-pressed={active}
            className={cn(
              'inline-flex items-center justify-center w-7 h-7 rounded-sm transition-colors',
              active
                ? 'bg-ink text-bg'
                : 'bg-transparent text-ink-faint hover:text-ink hover:bg-surface-hover',
            )}
          >
            {children}
          </button>
        }
      />
      <TooltipContent side="bottom">{label}</TooltipContent>
    </Tooltip>
  )
}
