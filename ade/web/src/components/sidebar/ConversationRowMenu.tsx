import {
  FolderInput,
  Layers,
  Pencil,
  Pin,
  PinOff,
  RefreshCw,
  Trash2,
  X,
} from '@iii-workers/icons'
import { ProjectIcon } from '@/components/projects/ProjectIcon'
import {
  DropdownMenuRadioGroup,
  DropdownMenuSeparator,
  DropdownMenuSub,
} from '@/components/shadcn/dropdown-menu'
import {
  ChatMenuItem,
  ChatMenuRadioItem,
  ChatMenuSubContent,
  ChatMenuSubTrigger,
} from '@/components/ui/ChatMenu'
import { NO_PROJECT } from '@/lib/backend/projects'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import { regenerateTitle, useTitleWriting } from '@/lib/title-regeneration'
import { ArrangeMenuItems } from './ArrangeMenu'
import type { ConversationRowProps } from './ConversationRow'
import { SettleMenuEntry } from './RowSettle'
import { SnoozeMenuEntry } from './RowSnooze'

/** The chat's menu, shared by its row and the title above the conversation. */
export function ConversationRowMenu({
  conversation,
  depth = 0,
  pinned,
  onTogglePin,
  projects,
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
  | 'conversation'
  | 'depth'
  | 'pinned'
  | 'onTogglePin'
  | 'projects'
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
  const titleWriting = useTitleWriting(conversation)
  const canRegenerate =
    useKnownChatCapabilities().regenerateTitle &&
    depth === 0 &&
    !conversation.parentId &&
    !conversation.draft
  const PinIcon = pinned ? PinOff : Pin
  const currentProject = conversation.projectId ?? NO_PROJECT
  return (
    <>
      <ChatMenuItem onClick={onDetails}>
        <Pencil aria-hidden />
        Conversation details
      </ChatMenuItem>
      {canRegenerate ? (
        <ChatMenuItem
          disabled={titleWriting}
          onClick={() => void regenerateTitle(conversation.id)}
        >
          <RefreshCw aria-hidden />
          {titleWriting ? 'Regenerating…' : 'Regenerate title'}
        </ChatMenuItem>
      ) : null}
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
                <ChatMenuRadioItem
                  key={project.id}
                  value={project.id}
                  label={project.name}
                >
                  <ProjectIcon project={project} />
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
