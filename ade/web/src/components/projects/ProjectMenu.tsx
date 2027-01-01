import { Ellipsis, Pencil, SquarePen, Trash2 } from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { MenuSheetTitle } from '@/components/sidebar/MenuSheetTitle'
import { ChatMenuContent, ChatMenuItem } from '@/components/ui/ChatMenu'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import { refreshChatProjects } from '@/hooks/use-chat-projects'
import {
  type ChatProject,
  deleteProject,
  tildePath,
} from '@/lib/backend/projects'

/** "Its 4 conversations stay, under No project." */
export function deleteProjectText(count: number): string {
  if (count === 0) return 'It has no conversations.'
  if (count === 1) return 'Its 1 conversation stays, under No project.'
  return `Its ${count} conversations stay, under No project.`
}

/** "3 conversations · ~/Projects/api", "No conversations · 2 folders" */
function aboutProject(count: number, folders: readonly string[] = []): string {
  const chats =
    count === 0
      ? 'No conversations'
      : `${count} ${count === 1 ? 'conversation' : 'conversations'}`
  const [only] = folders
  if (!only) return chats
  return `${chats} · ${folders.length === 1 ? tildePath(only) : `${folders.length} folders`}`
}

/**
 * The project's menu (chat-projects §1.3.2): "New conversation", "Edit
 * project…", "Delete project". Deleting confirms first; the conversations
 * stay, under No project.
 */
export function ProjectMenu({
  project,
  conversationCount,
  onNewConversation,
  onEdit,
  narrow = false,
  onDeleted,
  remove = deleteProject,
  arrange,
}: {
  project: Pick<ChatProject, 'id' | 'name'> &
    Partial<Pick<ChatProject, 'folders'>>
  /** Conversations in the project, for the confirmation's text. */
  conversationCount: number
  onNewConversation: () => void
  onEdit: () => void
  narrow?: boolean
  onDeleted?: () => void
  /** The engine call; tests replace it. */
  remove?: (id: string) => Promise<unknown>
  /** Move up / down and Archive, from the chat list. */
  arrange?: ReactNode
}) {
  const [menuOpen, setMenuOpen] = useState(false)
  const [confirming, setConfirming] = useState(false)
  return (
    <>
      <DropdownMenu open={menuOpen} onOpenChange={setMenuOpen}>
        <Tooltip disabled={narrow}>
          <TooltipTrigger
            render={
              <DropdownMenuTrigger
                aria-label={`more actions for project ${project.name}`}
                render={
                  <Button
                    variant="quiet"
                    // The header shows it with the pointer on the project; an
                    // open menu keeps it (conversation-tree.css).
                    data-project-menu=""
                    data-menu-open={menuOpen || undefined}
                    size={narrow ? 'icon-touch' : 'icon-sm'}
                  />
                }
              >
                <Ellipsis aria-hidden className="size-4" />
              </DropdownMenuTrigger>
            }
          />
          <TooltipContent side="bottom">More</TooltipContent>
        </Tooltip>
        <ChatMenuContent align="end" sideOffset={6} className="min-w-48">
          <MenuSheetTitle
            title={project.name}
            description={aboutProject(conversationCount, project.folders)}
          />
          <ChatMenuItem onClick={onNewConversation}>
            <SquarePen aria-hidden />
            New conversation
          </ChatMenuItem>
          <ChatMenuItem onClick={onEdit}>
            <Pencil aria-hidden />
            Edit project
          </ChatMenuItem>
          {arrange}
          <DropdownMenuSeparator className="my-1.5" />
          <ChatMenuItem
            variant="destructive"
            onClick={() => setConfirming(true)}
          >
            <Trash2 aria-hidden />
            Delete project
          </ChatMenuItem>
        </ChatMenuContent>
      </DropdownMenu>
      <ConfirmDialog
        open={confirming}
        onOpenChange={setConfirming}
        title={`Delete “${project.name}”?`}
        description={deleteProjectText(conversationCount)}
        confirmLabel="Delete"
        busyLabel="Deleting…"
        tone="danger"
        onConfirm={async () => {
          // A rejection stays in the dialog, under the description.
          await remove(project.id)
          void refreshChatProjects()
          onDeleted?.()
        }}
      />
    </>
  )
}
