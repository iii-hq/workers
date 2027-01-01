import { Archive, ChevronRight, Pin, Plus } from '@iii-workers/icons'
import type { KeyboardEvent, ReactNode } from 'react'
import { HarnessMark } from '@/components/chat/HarnessMark'
import { FolderGlyph, ProjectDot } from '@/components/projects/ProjectDot'
import {
  DropdownMenu,
  DropdownMenuGroup,
  DropdownMenuLabel,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { ChatMenuContent, ChatMenuItem } from '@/components/ui/ChatMenu'
import { IconButton } from '@/components/ui/IconButton'
import { MiddleTruncatePath } from '@/components/ui/MiddleTruncatePath'
import { Pressable } from '@/components/ui/Pressable'
import { type ChatProject, tildePath } from '@/lib/backend/projects'
import type { HarnessEntry } from '@/lib/harnesses'
import { cn } from '@/lib/utils'
import type { ReorderHandlers } from './ConversationSidebar'
import { FolderHoverCard } from './FolderHoverCard'

interface ConversationGroupHeaderProps {
  label: string
  /** Full project path behind a shortened label. */
  title?: string
  /** Sessions in the section, sub-agents included. */
  count: number
  collapsed: boolean
  onToggle: () => void
  /** Touch-sized header when the list is the whole narrow page. */
  narrow?: boolean
  /** A project folder rather than a date bucket: a folder, and a new chat. */
  project?: boolean
  /** What the section is, when its name alone wouldn't say. */
  glyph?: 'pinned' | 'archived'
  /** Start a chat in this project; the project header's trailing plus. */
  onCreate?: () => void
  /**
   * A chat project (chat-projects §1.3.1): drawn with its colour dot, the
   * conversation count, the "+" and its menu.
   */
  chatProject?: ChatProject
  /** Start a chat in one of the chat project's folders. */
  onCreateIn?: (folder: string) => void
  /** The project's "⋯" menu. */
  menu?: ReactNode
  /** The Archived section, or a project filed in it. */
  archived?: boolean
  /** Drag to rearrange the projects. */
  reorder?: ReorderHandlers
  /** A harness's section (Group by Harness): its whole catalogue row, so an
   *  agent the console doesn't know shows the logo it brings. */
  harness?: HarnessEntry
}

/**
 * A section of the chat list: its mark, its name and how many chats it has. A
 * press folds or unfolds it. A project's also starts a chat there ("+", which
 * asks for the folder when there are several) and has its own menu.
 */
export function ConversationGroupHeader({
  label,
  title,
  count,
  collapsed,
  onToggle,
  narrow = false,
  project = false,
  glyph,
  onCreate,
  chatProject,
  onCreateIn,
  menu,
  archived = false,
  reorder,
  harness,
}: ConversationGroupHeaderProps) {
  const name = chatProject?.name ?? label
  const lead = chatProject ? (
    <ProjectDot color={chatProject.color} />
  ) : project ? (
    <span data-project-icon="" className="inline-flex">
      <FolderGlyph />
    </span>
  ) : harness ? (
    <HarnessMark harness={harness} />
  ) : glyph === 'pinned' ? (
    <Pin aria-hidden className="size-4 shrink-0 text-ink-faint" />
  ) : glyph === 'archived' ? (
    <Archive aria-hidden className="size-4 shrink-0 text-ink-faint" />
  ) : null
  const fold = (
    <ChevronRight
      aria-hidden
      className={cn(
        'iii-ui-motion-control size-4 shrink-0 text-ink-faint transition',
        !collapsed && 'rotate-90',
        // At the desk the mark leads, and the fold shows when it is of use.
        !narrow &&
          !collapsed &&
          'pointer-fine:opacity-0 group-hover/section:opacity-100 group-focus-within/section:opacity-100',
      )}
    />
  )
  const toggle = (
    <Pressable
      aria-expanded={!collapsed}
      title={chatProject ? undefined : title}
      onClick={onToggle}
      data-harness-section={harness?.id}
      className={cn(
        'flex min-w-0 flex-1 items-center self-stretch rounded-md text-left font-inter font-medium',
        narrow
          ? 'gap-2 pl-3 text-sm text-ink'
          : 'gap-1.5 pl-2.5 text-body text-ink-faint',
      )}
    >
      {narrow ? fold : null}
      {lead}
      <span className="min-w-0 truncate">{name}</span>
      <span
        aria-hidden
        className="shrink-0 pl-0.5 font-normal text-ink-faint tabular-nums"
      >
        {count}
      </span>
      {narrow ? null : fold}
    </Pressable>
  )
  return (
    <div
      data-chat-project={chatProject?.id}
      {...dragProps(reorder)}
      data-archived={archived || undefined}
      className={cn(
        project || chatProject
          ? 'conversation-project-header'
          : 'conversation-group-header',
        'group/section flex w-full min-w-0 items-center rounded-md',
        narrow ? 'min-h-11 pr-1' : 'min-h-9 pr-1',
      )}
    >
      {reorder ? <span aria-hidden className="reorder-grip" /> : null}
      {chatProject ? (
        <FolderHoverCard
          name={chatProject.name}
          folders={chatProject.folders}
          color={chatProject.color}
          count={count}
          disabled={narrow}
          trigger={toggle}
        />
      ) : (
        toggle
      )}
      {/* The plus ends the header, where every project has it. */}
      {menu}
      {chatProject && onCreateIn ? (
        <NewInProject
          project={chatProject}
          narrow={narrow}
          onCreateIn={onCreateIn}
        />
      ) : project && onCreate ? (
        <IconButton
          label={`New chat in ${label}`}
          tooltip={narrow ? false : undefined}
          size={narrow ? 'touch' : 'sm'}
          data-project-new=""
          onClick={onCreate}
        >
          <Plus aria-hidden />
        </IconButton>
      ) : null}
    </div>
  )
}

/** A chat project's "+": with several folders it asks which one. */
function NewInProject({
  project,
  narrow,
  onCreateIn,
}: {
  project: ChatProject
  narrow: boolean
  onCreateIn: (folder: string) => void
}) {
  const label = `New conversation in ${project.name}`
  const [only, ...others] = project.folders
  if (!only) return null
  const button = (
    <IconButton
      label={label}
      tooltip={narrow ? false : undefined}
      size={narrow ? 'touch' : 'sm'}
      data-project-new=""
      onClick={others.length === 0 ? () => onCreateIn(only) : undefined}
    >
      <Plus aria-hidden />
    </IconButton>
  )
  if (others.length === 0) return button
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={button} />
      <ChatMenuContent align="end" sideOffset={6} className="min-w-56">
        <DropdownMenuGroup>
          <DropdownMenuLabel>Choose a folder</DropdownMenuLabel>
          {project.folders.map((folder) => (
            <ChatMenuItem key={folder} onClick={() => onCreateIn(folder)}>
              <FolderGlyph color={project.color} />
              <MiddleTruncatePath
                keepMono
                path={tildePath(folder)}
                title={folder}
                variant="menu"
              />
            </ChatMenuItem>
          ))}
        </DropdownMenuGroup>
      </ChatMenuContent>
    </DropdownMenu>
  )
}

/** A header the reader can drag among the projects. */
function dragProps(reorder?: ReorderHandlers) {
  if (!reorder) return {}
  return {
    draggable: true,
    'data-dragging': reorder.dragging || undefined,
    'data-drop': reorder.dropEdge,
    onDragStart: reorder.onDragStart,
    onDragOver: reorder.onDragOver,
    onDrop: reorder.onDrop,
    onDragEnd: reorder.onDragEnd,
    // ⌥↑ / ⌥↓ from the focused header moves the project.
    onKeyDown: (event: KeyboardEvent<HTMLDivElement>) => {
      if (!event.altKey) return
      if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return
      event.preventDefault()
      const step = event.key === 'ArrowUp' ? -1 : 1
      if (step < 0 ? reorder.canMoveUp : reorder.canMoveDown) {
        const focused = document.activeElement as HTMLElement | null
        reorder.onMove(step)
        requestAnimationFrame(() => focused?.focus())
      }
    },
  }
}
