import { ChevronRight, Plus } from '@iii-workers/icons'
import type { KeyboardEvent, ReactNode } from 'react'
import { HarnessMark } from '@/components/chat/HarnessMark'
import { FolderGlyph, ProjectDot } from '@/components/projects/ProjectDot'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuGroup,
  DropdownMenuLabel,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { ChatMenuContent, ChatMenuItem } from '@/components/ui/ChatMenu'
import { MiddleTruncatePath } from '@/components/ui/MiddleTruncatePath'
import { Pressable } from '@/components/ui/Pressable'
import { type ChatProject, tildePath } from '@/lib/backend/projects'
import { cn } from '@/lib/utils'
import type { ReorderHandlers } from './ConversationSidebar'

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
  /**
   * A project folder rather than a date bucket: drawn as the folder's own
   * row (tile, name, new-chat action) with its chats nested under it.
   */
  project?: boolean
  /** Start a chat in this project; the project header's trailing plus. */
  onCreate?: () => void
  /**
   * A chat project (chat-projects §1.3.1): drawn with its colour dot, the
   * folder count (the conversation count on a phone), the "+" and its menu.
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
  /** A harness's section (Group by Harness): its logo leads the label. */
  harnessId?: string
}

/**
 * A section label in the conversation tree: quiet ghost ink, the disclosure
 * caret right after the label the way a tree row carries it, and the section
 * count on the trailing edge. Reads as chrome rather than as another row — it
 * is shorter than the 28px row and never takes the selected wash.
 */
export function ConversationGroupHeader({
  label,
  title,
  count,
  collapsed,
  onToggle,
  narrow = false,
  project = false,
  onCreate,
  chatProject,
  onCreateIn,
  menu,
  archived = false,
  reorder,
  harnessId,
}: ConversationGroupHeaderProps) {
  if (chatProject) {
    return (
      <ChatProjectHeader
        reorder={reorder}
        archived={archived}
        project={chatProject}
        count={count}
        collapsed={collapsed}
        onToggle={onToggle}
        narrow={narrow}
        onCreateIn={onCreateIn}
        menu={menu}
      />
    )
  }
  if (project) {
    return (
      <ProjectHeader
        reorder={reorder}
        archived={archived}
        menu={menu}
        label={label}
        title={title}
        count={count}
        collapsed={collapsed}
        onToggle={onToggle}
        narrow={narrow}
        onCreate={onCreate}
      />
    )
  }
  if (harnessId) {
    // A harness's section: its logo in the rows' glyph column, so it sits
    // right above the chats' state dots, then its name in full ink.
    return (
      <Pressable
        aria-expanded={!collapsed}
        onClick={onToggle}
        data-harness-section={harnessId}
        className={cn(
          'conversation-group-header iii-ui-motion-control mt-2 flex w-full min-w-0 items-center gap-2.5 rounded-sm border-0 bg-transparent pr-3 pl-3 text-left font-inter text-sm font-medium text-ink transition-colors hover:bg-surface-hover',
          narrow ? 'min-h-11' : 'min-h-8',
        )}
      >
        <HarnessMark harness={{ id: harnessId, name: label }} />
        <span className="truncate">{label}</span>
        <ChevronRight
          aria-hidden
          className={cn(
            'iii-ui-motion-control -ml-1 size-4 shrink-0 text-ink-ghost transition-transform',
            !collapsed && 'rotate-90',
          )}
        />
        <span
          aria-hidden
          className="ml-auto pl-2 font-normal text-xs text-ink-ghost tabular-nums"
        >
          {count}
        </span>
      </Pressable>
    )
  }
  return (
    <Pressable
      aria-expanded={!collapsed}
      title={title}
      onClick={onToggle}
      className={cn(
        'conversation-group-header iii-ui-motion-control mt-1.5 flex w-full min-w-0 items-center rounded-sm border-0 bg-transparent pr-3 pl-2.5 text-left font-inter font-medium text-ink-ghost transition-colors hover:bg-surface-hover hover:text-ink-faint',
        narrow ? 'min-h-11 text-sm' : 'min-h-7 text-sm',
      )}
    >
      <span className="truncate">{label}</span>
      <ChevronRight
        aria-hidden
        className={cn(
          'iii-ui-motion-control ml-0.5 size-4 shrink-0 transition-transform',
          !collapsed && 'rotate-90',
        )}
      />
      <span
        aria-hidden
        className="ml-auto pl-2 font-normal text-xs text-ink-ghost tabular-nums"
      >
        {count}
      </span>
    </Pressable>
  )
}

/**
 * A chat project's header (chat-projects §1.3.1): an 8px colour dot, the
 * name, then "3 folders" (a phone shows the conversation count instead), a
 * "+" for a new conversation in the project — on hover with a mouse, always
 * on touch — and the "⋯" menu. A tap folds or unfolds the project. With
 * several folders the "+" asks which one.
 */
function ChatProjectHeader({
  project,
  count,
  collapsed,
  onToggle,
  narrow,
  onCreateIn,
  menu,
  reorder,
  archived,
}: {
  reorder?: ReorderHandlers
  archived?: boolean
  project: ChatProject
  count: number
  collapsed: boolean
  onToggle: () => void
  narrow: boolean
  onCreateIn?: (folder: string) => void
  menu?: ReactNode
}) {
  const folders = project.folders.length
  // The header shows it with the pointer on the project (conversation-tree.css).
  const plus = (
    <Button
      variant="quiet"
      size={narrow ? 'icon-touch' : 'icon-sm'}
      data-project-new=""
    />
  )
  const plusLabel = `New conversation in ${project.name}`
  return (
    <div
      data-chat-project={project.id}
      {...dragProps(reorder)}
      data-archived={archived || undefined}
      className={cn(
        // The actions line up with the name row, under the folder line.
        'conversation-project-header group/project flex w-full min-w-0 items-end gap-0.5 rounded-sm pt-1 pr-1',
        narrow ? 'min-h-12' : 'min-h-8',
      )}
    >
      {reorder ? <span aria-hidden className="reorder-grip" /> : null}
      <Pressable
        aria-expanded={!collapsed}
        title={project.folders.map(tildePath).join('\n')}
        onClick={onToggle}
        className="flex min-w-0 flex-1 flex-col self-stretch rounded-sm border-0 bg-transparent pl-3 text-left font-inter"
      >
        <HeaderFolders folders={project.folders} />
        <span
          className={cn(
            'flex min-w-0 items-center gap-2.5',
            narrow ? 'min-h-11' : 'min-h-7',
          )}
        >
          <ProjectDot color={project.color} />
          <span
            className={cn(
              'min-w-0 truncate font-medium text-ink',
              narrow ? 'text-base' : 'text-sm',
            )}
          >
            {project.name}
          </span>
          {/* The name gets the width; the folder sits above it. A phone row
              has room for the chat count. */}
          {narrow ? (
            <span className="shrink-0 text-xs text-ink-faint tabular-nums">
              {count}
            </span>
          ) : null}
          <ChevronRight
            aria-hidden
            className={cn(
              'iii-ui-motion-control size-4 shrink-0 text-ink-ghost transition-transform',
              !collapsed && 'rotate-90',
            )}
          />
        </span>
      </Pressable>
      {onCreateIn && folders === 1 ? (
        <Tooltip disabled={narrow}>
          <TooltipTrigger
            render={
              <Button
                variant="quiet"
                data-project-new=""
                size={narrow ? 'icon-touch' : 'icon-sm'}
                aria-label={plusLabel}
                onClick={() => onCreateIn(project.folders[0])}
              >
                <Plus className="size-4" aria-hidden />
              </Button>
            }
          />
          <TooltipContent side="bottom">{plusLabel}</TooltipContent>
        </Tooltip>
      ) : onCreateIn && folders > 1 ? (
        <DropdownMenu>
          <Tooltip disabled={narrow}>
            <TooltipTrigger
              render={
                <DropdownMenuTrigger aria-label={plusLabel} render={plus}>
                  <Plus className="size-4" aria-hidden />
                </DropdownMenuTrigger>
              }
            />
            <TooltipContent side="bottom">{plusLabel}</TooltipContent>
          </Tooltip>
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
      ) : null}
      {menu}
    </div>
  )
}

/**
 * A project in the conversation tree, the way a workspace app lists repos:
 * a quiet outline folder (open while its chats show), the folder name in
 * full ink, and a plus that starts a chat already scoped to the folder. The
 * chats sit indented under it (`.conversation-project-rows`).
 */
function ProjectHeader({
  label,
  title,
  count,
  collapsed,
  onToggle,
  narrow,
  onCreate,
  menu,
  reorder,
  archived,
}: Omit<ConversationGroupHeaderProps, 'project'>) {
  return (
    <div
      {...dragProps(reorder)}
      data-archived={archived || undefined}
      className={cn(
        'conversation-project-header group/project flex w-full min-w-0 items-end gap-1 rounded-sm pr-1',
        title ? 'pt-1' : null,
        narrow ? 'min-h-12' : 'min-h-8',
      )}
    >
      {reorder ? <span aria-hidden className="reorder-grip" /> : null}
      <Pressable
        aria-expanded={!collapsed}
        title={title}
        onClick={onToggle}
        className="flex min-w-0 flex-1 flex-col self-stretch rounded-sm border-0 bg-transparent pl-2.5 text-left font-inter"
      >
        {title ? <HeaderFolders folders={[title]} /> : null}
        <span
          className={cn(
            'flex min-w-0 items-center gap-2.5',
            narrow ? 'min-h-11' : 'min-h-7',
          )}
        >
          <span data-project-icon="" className="inline-flex">
            <FolderGlyph />
          </span>
          <span
            className={cn(
              'min-w-0 truncate font-medium text-ink',
              narrow ? 'text-base' : 'text-sm',
            )}
          >
            {label}
          </span>
          <span
            aria-hidden
            className="shrink-0 text-xs text-ink-faint tabular-nums"
          >
            {count}
          </span>
        </span>
      </Pressable>
      {onCreate ? (
        <Tooltip disabled={narrow}>
          <TooltipTrigger
            render={
              <Button
                variant="quiet"
                data-project-new=""
                size={narrow ? 'icon-touch' : 'icon-sm'}
                onClick={onCreate}
                aria-label={`New chat in ${label}`}
              >
                <Plus className="size-4" aria-hidden />
              </Button>
            }
          />
          <TooltipContent side="bottom">{`New chat in ${label}`}</TooltipContent>
        </Tooltip>
      ) : null}
      {menu}
    </div>
  )
}

/**
 * Where a project lives, above its name: the first folder in Geist Mono,
 * shortened in the middle so its own name stays, and "+N" for the others
 * (all of them are in the header's tooltip). Indented to the name, past the
 * 16px glyph and its gap.
 */
function HeaderFolders({ folders }: { folders: readonly string[] }) {
  const [first] = folders
  if (!first) return null
  const more = folders.length - 1
  return (
    <span
      data-project-folders=""
      className="flex min-w-0 items-baseline gap-1 pl-6.5 font-mono text-meta text-ink-faint"
    >
      <MiddleTruncatePath
        keepMono
        path={tildePath(first)}
        title={folders.map(tildePath).join('\n')}
        variant="caption"
      />
      {more > 0 ? (
        <span className="shrink-0 tabular-nums">{`+${more}`}</span>
      ) : null}
    </span>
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
