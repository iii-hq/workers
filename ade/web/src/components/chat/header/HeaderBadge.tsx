import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { Badge } from '@/components/ui/Badge'
import { Pressable } from '@/components/ui/Pressable'
import { TouchTarget } from './TouchTarget'

/** A quiet word behind the chat's title: where it came from, when not a chat. */
export function HeaderBadge({
  label,
  tooltip,
  onClick,
}: {
  label: string
  tooltip: string
  /** Absent: plain text. */
  onClick?: () => void
}) {
  const badge = (
    <Badge variant="accent" className="min-w-0 shrink">
      <span className="truncate">{label}</span>
    </Badge>
  )
  // The title gives way last: a long name in here is cut first.
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          onClick ? (
            <Pressable
              data-header-badge=""
              data-abandons-rename=""
              aria-label={tooltip}
              onClick={onClick}
              className="relative ml-2 inline-flex min-w-0 max-w-48 shrink-[4] cursor-pointer rounded-sm"
            />
          ) : (
            <span
              data-header-badge=""
              className="ml-2 inline-flex min-w-0 max-w-48 shrink-[4]"
            />
          )
        }
      >
        {onClick ? <TouchTarget /> : null}
        {badge}
      </TooltipTrigger>
      <TooltipContent side="bottom">{tooltip}</TooltipContent>
    </Tooltip>
  )
}
