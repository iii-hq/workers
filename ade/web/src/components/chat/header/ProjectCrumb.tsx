import { Pencil, SquarePen } from '@iii-workers/icons'
import { useState } from 'react'
import { ProjectDot } from '@/components/projects/ProjectDot'
import { requestProjectDialog } from '@/components/projects/project-dialog-request'
import {
  ContextMenu,
  ContextMenuTrigger,
} from '@/components/shadcn/context-menu'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { ChatMenuContent, ChatMenuItem } from '@/components/ui/ChatMenu'
import { MiddleTruncate } from '@/components/ui/MiddleTruncate'
import { Pressable } from '@/components/ui/Pressable'
import type { ChatProject } from '@/lib/backend/projects'
import { TouchTarget } from './TouchTarget'

/** The chat's project: a click starts a new chat in it, its menu edits it. */
export function ProjectCrumb({
  project,
  onNewChat,
}: {
  project: ChatProject
  /** Absent: a click opens the project instead. */
  onNewChat?: () => void
}) {
  const [menuOpen, setMenuOpen] = useState(false)
  const edit = () =>
    requestProjectDialog({ mode: 'edit', projectId: project.id })
  const label = onNewChat
    ? `New chat in ${project.name}`
    : `Edit project ${project.name}`
  return (
    <ContextMenu open={menuOpen} onOpenChange={setMenuOpen}>
      <ContextMenuTrigger className="inline-flex min-w-0 max-w-full">
        <Tooltip>
          <TooltipTrigger
            render={
              <Pressable
                data-project-crumb=""
                data-abandons-rename=""
                aria-label={label}
                // The end of a long press clicks too.
                onClick={() => !menuOpen && (onNewChat ?? edit)()}
                className="relative inline-flex min-w-0 max-w-full cursor-pointer items-center gap-1.5 rounded-sm text-muted-foreground transition-colors hover:text-foreground"
              />
            }
          >
            <TouchTarget />
            <ProjectDot color={project.color} />
            <MiddleTruncate
              data-slot="workspace-breadcrumb-text"
              value={project.name}
              showTitle={false}
              variant="cap-aligned"
              // A narrow pane leaves the room to the chat's title: the
              // folder stands for the project, and its menu says the name.
              className="@max-[30rem]:hidden"
            />
          </TooltipTrigger>
          <TooltipContent side="bottom">{label}</TooltipContent>
        </Tooltip>
      </ContextMenuTrigger>
      <ChatMenuContent className="min-w-44">
        {onNewChat ? (
          <ChatMenuItem onClick={onNewChat}>
            <SquarePen aria-hidden />
            <span className="max-w-64 truncate">{label}</span>
          </ChatMenuItem>
        ) : null}
        <ChatMenuItem onClick={edit}>
          <Pencil aria-hidden />
          Edit project
        </ChatMenuItem>
      </ChatMenuContent>
    </ContextMenu>
  )
}
