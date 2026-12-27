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
import { SnoozeMenuEntry } from './RowSnooze'

/** What a chat's row offers in its menu: from its ⋯ and by a right-click. */
export function ConversationRowMenu({
  depth = 0,
  pinned = false,
  onTogglePin,
  onMoveToProject,
  snooze,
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
  | 'group'
  | 'reorder'
  | 'archived'
  | 'onToggleArchive'
  | 'archivedWith'
  /** Only for a row that has no button for it. */
  | 'onDiscardDraft'
  | 'onRemove'
> & {
  /** Open the details dialog, which the row holds. */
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
      <ChatMenuItem disabled={!onTogglePin} onClick={() => onTogglePin?.()}>
        <PinIcon aria-hidden />
        {pinned ? 'Unpin' : 'Pin'}
      </ChatMenuItem>
      {snooze ? <SnoozeMenuEntry {...snooze} /> : null}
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
      <DropdownMenuSeparator className="my-1.5" />
      {onDiscardDraft ? (
        <ChatMenuItem onClick={(event) => onDiscardDraft(event.detail === 0)}>
          <X aria-hidden />
          Discard draft
        </ChatMenuItem>
      ) : null}
      <ChatMenuItem variant="destructive" onClick={onRemove}>
        <Trash2 aria-hidden />
        Delete
      </ChatMenuItem>
    </>
  )
}
