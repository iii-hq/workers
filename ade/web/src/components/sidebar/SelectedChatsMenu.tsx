import {
  Archive,
  Check,
  Layers,
  Mail,
  Pin,
  PinOff,
  RotateCcw,
  Trash2,
  X,
} from '@iii-workers/icons'
import {
  DropdownMenuGroup,
  DropdownMenuLabel,
  DropdownMenuSeparator,
} from '@/components/shadcn/dropdown-menu'
import { ChatMenuItem } from '@/components/ui/ChatMenu'
import { SnoozeMenuEntry } from './RowSnooze'

/** What can be done with the selected chats. */
export type SelectedAction =
  | 'pin'
  | 'unpin'
  | 'unread'
  | 'snooze'
  | 'wake'
  | 'settle'
  | 'reopen'
  | 'group'
  | 'ungroup'
  | 'archive'
  | 'delete'
  | 'clear'

interface SelectedChatsMenuProps {
  count: number
  /** For how many of them each is; none: it isn't offered. */
  counts: Readonly<Record<Exclude<SelectedAction, 'clear'>, number>>
  /** Some are in a group already. */
  grouped: boolean
  /** Looks at the chats anew: they went on while the menu was open. */
  run: (
    action: SelectedAction,
    from: { keyboard: boolean; until?: number },
  ) => void
}

/** The menu of a selected row: for all of the selected ones. */
export function SelectedChatsMenu({
  count,
  counts,
  grouped,
  run,
}: SelectedChatsMenuProps) {
  const item = (
    action: Exclude<SelectedAction, 'snooze' | 'wake' | 'clear'>,
    name: string,
    Icon: typeof Pin,
  ) =>
    counts[action] > 0 ? (
      <ChatMenuItem
        onClick={(event) => run(action, { keyboard: event.detail === 0 })}
      >
        <Icon aria-hidden />
        {`${name} (${counts[action]})`}
      </ChatMenuItem>
    ) : null
  return (
    <DropdownMenuGroup>
      <DropdownMenuLabel>{count} chats selected</DropdownMenuLabel>
      {item('pin', 'Pin', Pin)}
      {item('unpin', 'Unpin', PinOff)}
      {item('unread', 'Mark unread', Mail)}
      {counts.snooze > 0 ? (
        <SnoozeMenuEntry
          onSnooze={({ until }, keyboard) => run('snooze', { keyboard, until })}
          suffix={` (${counts.snooze})`}
        />
      ) : null}
      {counts.wake > 0 ? (
        <SnoozeMenuEntry
          asleep
          onWake={(keyboard) => run('wake', { keyboard })}
          suffix={` (${counts.wake})`}
        />
      ) : null}
      {item('settle', 'Settle', Check)}
      {item('reopen', 'Reopen', RotateCcw)}
      {item('group', grouped ? 'Move to group…' : 'Add to group…', Layers)}
      {item('ungroup', 'Remove from group', X)}
      {item('archive', 'Archive', Archive)}
      {item('delete', 'Delete', Trash2)}
      <DropdownMenuSeparator className="my-1.5" />
      <ChatMenuItem onClick={() => run('clear', { keyboard: false })}>
        Clear selection
      </ChatMenuItem>
    </DropdownMenuGroup>
  )
}
