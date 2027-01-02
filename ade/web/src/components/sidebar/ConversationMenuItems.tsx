import { FolderInput, Pencil, Pin, PinOff, Trash2, X } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { ProjectDot } from '@/components/projects/ProjectDot'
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
import { type ChatProject, NO_PROJECT } from '@/lib/backend/projects'
import { type ArrangeActions, ArrangeMenuItems } from './ArrangeMenu'

interface ConversationMenuItemsProps {
  /** The project the chat is in; absent or `none`: No project. */
  projectId?: string
  onOpenDetails: () => void
  /** The projects of "Move to project", which needs `onMoveToProject` too. */
  projects?: readonly ChatProject[]
  onMoveToProject?: (projectId: string) => Promise<void> | void
  pinned: boolean
  onTogglePin?: () => void
  move?: ArrangeActions['move']
  archived?: boolean
  onToggleArchive?: () => void
  onDiscardDraft?: (keyboard: boolean) => void
  /** Absent: the menu has no Delete. */
  onRemove?: () => void
  /** What only this place adds, after the details. */
  children?: ReactNode
}

/** What a chat's menu offers, in its row of the list and in its header. */
export function ConversationMenuItems({
  projectId = NO_PROJECT,
  onOpenDetails,
  projects,
  onMoveToProject,
  pinned,
  onTogglePin,
  move,
  archived,
  onToggleArchive,
  onDiscardDraft,
  onRemove,
  children,
}: ConversationMenuItemsProps) {
  const PinIcon = pinned ? PinOff : Pin
  return (
    <>
      <ChatMenuItem onClick={onOpenDetails}>
        <Pencil aria-hidden />
        Conversation details
      </ChatMenuItem>
      {children}
      {projects && onMoveToProject ? (
        <DropdownMenuSub>
          <ChatMenuSubTrigger>
            <FolderInput aria-hidden />
            Move to project
          </ChatMenuSubTrigger>
          <ChatMenuSubContent data-row-menu="" className="min-w-48">
            <DropdownMenuRadioGroup
              value={projectId}
              onValueChange={(value) => {
                if (typeof value !== 'string') return
                if (value !== projectId) {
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
      </ChatMenuItem>
      <ArrangeMenuItems
        move={move}
        archived={archived}
        onToggleArchive={onToggleArchive}
      />
      {onDiscardDraft || onRemove ? (
        <DropdownMenuSeparator className="my-1.5" />
      ) : null}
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
