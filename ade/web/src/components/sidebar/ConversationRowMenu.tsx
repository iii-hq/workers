import {
  FolderInput,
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
import { SnoozeMenuEntry } from './RowSnooze'

/** What a chat's row offers in its menu: from its ⋯ and by a right-click. */
export function ConversationRowMenu({
  conversation,
  depth = 0,
  pinned = false,
  onTogglePin,
  projects,
  onMoveToProject,
  snooze,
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
      <ChatMenuItem
        disabled={!onTogglePin}
        onClick={(event) => onTogglePin?.(event.detail === 0)}
      >
        <PinIcon aria-hidden />
        {pinned ? 'Unpin' : 'Pin'}
      </ChatMenuItem>
      {snooze ? <SnoozeMenuEntry {...snooze} /> : null}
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
