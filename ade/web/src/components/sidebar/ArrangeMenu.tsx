import {
  Archive,
  ArchiveRestore,
  ArrowDown,
  ArrowUp,
  Ellipsis,
} from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuShortcut,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { ChatMenuContent, ChatMenuItem } from '@/components/ui/ChatMenu'

export interface ArrangeActions {
  /** Move up / Move down, the keyboard way to rearrange. */
  move?: {
    onMove: (step: -1 | 1) => void
    canMoveUp: boolean
    canMoveDown: boolean
  }
  archived?: boolean
  onToggleArchive?: () => void
  /** Why it can't be archived by itself: shown greyed out, with this. */
  archivedWith?: string
  /** The key that archives this one. */
  shortcut?: string
  /** Names the menu items for a project or a group rather than a chat. */
  noun?: 'project' | 'group'
}

/** Move up, Move down and Archive / Unarchive, for any row's or header's menu. */
export function ArrangeMenuItems({
  move,
  archived = false,
  onToggleArchive,
  archivedWith,
  shortcut,
  noun,
}: ArrangeActions) {
  const suffix = noun ? ` ${noun}` : ''
  return (
    <>
      {move ? (
        <>
          <ChatMenuItem
            disabled={!move.canMoveUp}
            onClick={() => move.onMove(-1)}
          >
            <ArrowUp aria-hidden />
            Move up
            <DropdownMenuShortcut>⌥↑</DropdownMenuShortcut>
          </ChatMenuItem>
          <ChatMenuItem
            disabled={!move.canMoveDown}
            onClick={() => move.onMove(1)}
          >
            <ArrowDown aria-hidden />
            Move down
            <DropdownMenuShortcut>⌥↓</DropdownMenuShortcut>
          </ChatMenuItem>
        </>
      ) : null}
      {onToggleArchive ? (
        <ChatMenuItem onClick={onToggleArchive}>
          {archived ? <ArchiveRestore aria-hidden /> : <Archive aria-hidden />}
          {archived ? `Unarchive${suffix}` : `Archive${suffix}`}
          {shortcut ? (
            <DropdownMenuShortcut>{shortcut}</DropdownMenuShortcut>
          ) : null}
        </ChatMenuItem>
      ) : archivedWith ? (
        <ChatMenuItem disabled>
          <Archive aria-hidden />
          <span className="flex flex-col">
            Archive
            <span className="text-xs">{archivedWith}</span>
          </span>
        </ChatMenuItem>
      ) : null}
    </>
  )
}

/** The ⋯ of a folder project's header: only the arrange actions. */
export function GroupArrangeMenu({
  label,
  narrow = false,
  ...actions
}: ArrangeActions & { label: string; narrow?: boolean }) {
  const [open, setOpen] = useState(false)
  return (
    <DropdownMenu open={open} onOpenChange={setOpen}>
      <Tooltip disabled={narrow}>
        <TooltipTrigger
          render={
            <DropdownMenuTrigger
              aria-label={`more actions for project ${label}`}
              render={
                <Button
                  variant="quiet"
                  data-project-menu=""
                  data-menu-open={open || undefined}
                  size={narrow ? 'icon-touch' : 'icon-sm'}
                />
              }
            >
              <Ellipsis aria-hidden className="size-4" />
            </DropdownMenuTrigger>
          }
        />
        <TooltipContent side="bottom" sideOffset={8}>
          More
        </TooltipContent>
      </Tooltip>
      <ChatMenuContent align="end" sideOffset={6} className="min-w-44">
        <ArrangeMenuItems {...actions} noun="project" />
      </ChatMenuContent>
    </DropdownMenu>
  )
}
