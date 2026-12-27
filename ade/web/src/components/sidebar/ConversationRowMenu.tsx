import {
  FolderInput,
  Layers,
  Mail,
  Pencil,
  Pin,
  PinOff,
  Trash2,
  X,
} from '@iii-workers/icons'
import { ProjectDot } from '@/components/projects/ProjectDot'
import {
  DropdownMenuRadioGroup,
  DropdownMenuSeparator,
  DropdownMenuShortcut,
  DropdownMenuSub,
} from '@/components/shadcn/dropdown-menu'
import {
  ChatMenuItem,
  ChatMenuRadioItem,
  ChatMenuSubContent,
  ChatMenuSubTrigger,
} from '@/components/ui/ChatMenu'
import { NO_PROJECT } from '@/lib/backend/projects'
import { ArrangeMenuItems } from './ArrangeMenu'
import type { ConversationRowProps } from './ConversationRow'
import { SnoozeMenuEntry } from './RowSnooze'
import { ARCHIVE_KEY, keyLabel, PIN_KEY } from './use-list-commands'

/** What a chat's row offers in its menu: from its ⋯ and by a right-click. */
export function ConversationRowMenu({
  conversation,
  depth = 0,
  pinned = false,
  onTogglePin,
  onMarkUnread,
  projects,
  onMoveToProject,
  snooze,
  group,
  reorder,
  archived = false,
  onToggleArchive,
  archivedWith,
  onDiscardDraft,
  onRemove,
  keys = false,
  onDetails,
}: Pick<
  ConversationRowProps,
  | 'conversation'
  | 'depth'
  | 'pinned'
  | 'onTogglePin'
  | 'onMarkUnread'
  | 'projects'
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
  /** It is the open chat, which the keys are for. */
  keys?: boolean
  /** Open the details dialog, which the row holds. */
  onDetails: () => void
}) {
  const PinIcon = pinned ? PinOff : Pin
  const currentProject = conversation.projectId ?? NO_PROJECT
  return (
    <>
      <ChatMenuItem onClick={onDetails}>
        <Pencil aria-hidden />
        Conversation details
      </ChatMenuItem>
      {projects && onMoveToProject && depth === 0 ? (
        <DropdownMenuSub>
          <ChatMenuSubTrigger>
            <FolderInput aria-hidden />
            Move to project
          </ChatMenuSubTrigger>
          <ChatMenuSubContent data-row-menu="" className="min-w-48">
            <DropdownMenuRadioGroup
              value={currentProject}
              onValueChange={(value) => {
                if (typeof value !== 'string') return
                if (value !== currentProject) {
                  void Promise.resolve(onMoveToProject(value)).catch(
                    () => undefined,
                  )
                }
              }}
            >
              {projects.map((project) => (
                <ChatMenuRadioItem key={project.id} value={project.id}>
                  <ProjectDot color={project.color} />
                  <span className="truncate">{project.name}</span>
                </ChatMenuRadioItem>
              ))}
              <ChatMenuRadioItem value={NO_PROJECT}>
                No project
              </ChatMenuRadioItem>
            </DropdownMenuRadioGroup>
          </ChatMenuSubContent>
        </DropdownMenuSub>
      ) : null}
      <ChatMenuItem disabled={!onTogglePin} onClick={() => onTogglePin?.()}>
        <PinIcon aria-hidden />
        {pinned ? 'Unpin' : 'Pin'}
        {keys && onTogglePin ? (
          <DropdownMenuShortcut>{keyLabel(PIN_KEY)}</DropdownMenuShortcut>
        ) : null}
      </ChatMenuItem>
      {onMarkUnread ? (
        <ChatMenuItem onClick={onMarkUnread}>
          <Mail aria-hidden />
          Mark unread
        </ChatMenuItem>
      ) : null}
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
        shortcut={keys ? keyLabel(ARCHIVE_KEY) : undefined}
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
