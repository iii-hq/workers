import { Ellipsis } from '@iii-workers/icons'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { IconButton } from '@/components/ui/IconButton'
import type { PaneTabControls, PaneTabView } from './PaneTabStrip'

interface PaneTabMenuProps {
  tab: PaneTabView
  active: boolean
  index: number
  count: number
  onMove: (from: number, to: number) => void
  onTransfer: PaneTabControls['onTransfer']
}

export function PaneTabMenu({
  tab,
  active,
  index,
  count,
  onMove,
  onTransfer,
}: PaneTabMenuProps) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <IconButton
            label={`Move ${tab.label}`}
            size="xs"
            tooltip={false}
            data-tab-menu=""
            tabIndex={active ? 0 : -1}
          >
            <Ellipsis aria-hidden className="size-4" />
          </IconButton>
        }
      />
      <DropdownMenuContent align="end">
        {index > 0 ? (
          <DropdownMenuItem onClick={() => onMove(index, index - 1)}>
            Move left
          </DropdownMenuItem>
        ) : null}
        {index + 1 < count ? (
          <DropdownMenuItem onClick={() => onMove(index, index + 1)}>
            Move right
          </DropdownMenuItem>
        ) : null}
        {onTransfer
          ? tab.moves?.map(({ label, target }) => (
              <DropdownMenuItem
                key={label}
                onClick={() => onTransfer(tab.id, target)}
              >
                {label}
              </DropdownMenuItem>
            ))
          : null}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
