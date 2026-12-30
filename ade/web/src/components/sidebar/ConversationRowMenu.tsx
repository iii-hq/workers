import {
  FolderInput,
  Layers,
  Pencil,
  Pin,
  PinOff,
  Trash2,
  X,
} from '@iii-workers/icons'
import { DropdownMenuSeparator } from '@/components/shadcn/dropdown-menu'
import { ChatMenuItem } from '@/components/ui/ChatMenu'
import { ArrangeMenuItems } from './ArrangeMenu'
import type { ConversationRowProps } from './ConversationRow'
import { SettleMenuEntry } from './RowSettle'
import { SnoozeMenuEntry } from './RowSnooze'

/** The chat's menu, shared by its row and the title above the conversation. */
export function ConversationRowMenu({
  depth = 0,
  pinned,
  onTogglePin,
  onMoveToProject,
  snooze,
  settle,
  group,
  reorder,
  archived = false,
  onToggleArchive,
  archivedWith,
  onDiscardDraft,
  onRemove,
  onDetails,
}: Pick<
  ConversationRowProps,
  | 'depth'
  | 'pinned'
  | 'onTogglePin'
  | 'onMoveToProject'
  | 'snooze'
  | 'settle'
  | 'group'
  | 'reorder'
  | 'archived'
  | 'onToggleArchive'
  | 'archivedWith'
  /** Only for a row that has no button for it. */
  | 'onDiscardDraft'
> & {
  /** Only the list offers deletion. */
  onRemove?: () => void
  onDetails: () => void
}) {
  const PinIcon = pinned ? PinOff : Pin
  return (
    <>
      <ChatMenuItem onClick={onDetails}>
        <Pencil aria-hidden />
        Conversation details
      </ChatMenuItem>
      {onMoveToProject && depth === 0 ? (
        <ChatMenuItem onClick={onMoveToProject}>
          <FolderInput aria-hidden />
          Move to project…
        </ChatMenuItem>
      ) : null}
      {pinned !== undefined ? (
        <ChatMenuItem disabled={!onTogglePin} onClick={onTogglePin}>
          <PinIcon aria-hidden />
          {pinned ? 'Unpin' : 'Pin'}
        </ChatMenuItem>
      ) : null}
      {snooze ? <SnoozeMenuEntry {...snooze} /> : null}
      {settle ? <SettleMenuEntry {...settle} /> : null}
      {group ? (
        <ChatMenuItem onClick={group.onAsk}>
          <Layers aria-hidden />
          {group.grouped ? 'Move to group…' : 'Add to group…'}
        </ChatMenuItem>
      ) : null}
      {group?.grouped ? (
        <ChatMenuItem onClick={(event) => group.onLeave(event.detail === 0)}>
          <X aria-hidden />
          Remove from group
        </ChatMenuItem>
      ) : null}
      <ArrangeMenuItems
        move={reorder}
        archived={archived}
        onToggleArchive={onToggleArchive}
        archivedWith={archivedWith}
      />
      {onRemove ? <DropdownMenuSeparator className="my-1.5" /> : null}
      {onDiscardDraft ? (
        <ChatMenuItem onClick={(event) => onDiscardDraft(event.detail === 0)}>
          <X aria-hidden />
          Discard draft
        </ChatMenuItem>
      ) : null}
      {onRemove ? (
        <ChatMenuItem variant="destructive" onClick={onRemove}>
          <Trash2 aria-hidden />
          Delete
        </ChatMenuItem>
      ) : null}
    </>
  )
}
