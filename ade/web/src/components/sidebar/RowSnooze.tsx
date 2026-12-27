/**
 * From T3 Code (`SnoozeMenuButton` of apps/web/src/components/sidebar/
 * SidebarThreadRow.tsx and the snooze entries of components/
 * threadActionMenu.logic.ts, at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the console's menu parts, icons and tooltip. A sleeping chat
 * has a button to wake it in the clock's place, and the menu says why a chat
 * can't be snoozed. "Woke" is a label of the row, not a button to dismiss.
 */
import { BellRing, Clock } from '@iii-workers/icons'
import {
  DropdownMenu,
  DropdownMenuSub,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import {
  ChatMenuContent,
  ChatMenuItem,
  ChatMenuSubContent,
  ChatMenuSubTrigger,
} from '@/components/ui/ChatMenu'
import { TreeItemAction } from '@/components/ui/TreeItemAction'
import { SnoozeMenuItems } from '../chat/SnoozeMenu'

/** What a row, or a group's header, can do about sleep. */
export interface RowSnoozeActions {
  asleep?: boolean
  /** Why it can't be snoozed: shown greyed out, with this. */
  hold?: string
  /** `keyboard`: what was used is gone with the row, focus goes to Undo. */
  onSnooze?: (to: { until?: number }, keyboard: boolean) => void
  onWake?: (keyboard: boolean) => void
}

/** The clock among a row's controls, for a pointer that hovers. */
export function RowSnoozeButton({
  title,
  asleep = false,
  hold,
  onSnooze,
  onWake,
  open,
  onOpenChange,
}: RowSnoozeActions & {
  title: string
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  if (asleep)
    return onWake ? (
      <Tooltip>
        <TooltipTrigger
          render={
            <TreeItemAction
              data-pointer="fine"
              aria-label={`wake ${title}`}
              onClick={(event) => onWake(event.detail === 0)}
            >
              <BellRing aria-hidden />
            </TreeItemAction>
          }
        />
        <TooltipContent side="bottom" sideOffset={8}>
          Wake now
        </TooltipContent>
      </Tooltip>
    ) : null
  if (!onSnooze || hold) return null
  return (
    <DropdownMenu open={open} onOpenChange={onOpenChange}>
      <Tooltip>
        <TooltipTrigger
          render={
            <DropdownMenuTrigger
              render={<TreeItemAction data-pointer="fine" />}
              aria-label={`snooze ${title}`}
            >
              <Clock aria-hidden />
            </DropdownMenuTrigger>
          }
        />
        <TooltipContent side="bottom" sideOffset={8}>
          Snooze
        </TooltipContent>
      </Tooltip>
      <ChatMenuContent align="end" sideOffset={6} className="min-w-48">
        <SnoozeMenuItems onSnooze={onSnooze} />
      </ChatMenuContent>
    </DropdownMenu>
  )
}

/** The same in a menu: "Snooze" with its times, or "Wake". */
export function SnoozeMenuEntry({
  asleep = false,
  hold,
  onSnooze,
  onWake,
  noun,
  suffix = noun ? ` ${noun}` : '',
}: RowSnoozeActions & {
  noun?: 'group'
  /** After the word, such as how many chats it is for. */
  suffix?: string
}) {
  if (asleep)
    return onWake ? (
      <ChatMenuItem onClick={(event) => onWake(event.detail === 0)}>
        <BellRing aria-hidden />
        {`Wake${suffix}`}
      </ChatMenuItem>
    ) : null
  if (!onSnooze) return null
  if (hold)
    return (
      <ChatMenuItem disabled>
        <Clock aria-hidden />
        <span className="flex flex-col">
          {`Snooze${suffix}`}
          <span className="text-xs">{hold}</span>
        </span>
      </ChatMenuItem>
    )
  return (
    <DropdownMenuSub>
      <ChatMenuSubTrigger>
        <Clock aria-hidden />
        {`Snooze${suffix}`}
      </ChatMenuSubTrigger>
      <ChatMenuSubContent data-row-menu="" className="min-w-48">
        <SnoozeMenuItems onSnooze={onSnooze} />
      </ChatMenuSubContent>
    </DropdownMenuSub>
  )
}
