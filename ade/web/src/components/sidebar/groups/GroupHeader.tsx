/**
 * From T3 Code (apps/web/src/components/sidebar/SidebarThreadGroup.tsx at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the console's header line, menu parts, icons and tokens; the
 * order moves with the list's own drag; no pull requests and no shared wake
 * time (the sleeping chats of a group stand under Snoozed).
 */
import {
  Check,
  ChevronRight,
  Ellipsis,
  Pencil,
  Pin,
  PinOff,
  RotateCcw,
  SquarePen,
  X,
} from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import { FolderGlyph } from '@/components/projects/ProjectDot'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import {
  ChatMenuContent,
  ChatMenuItem,
  ChatMenuSubContent,
  ChatMenuSubTrigger,
} from '@/components/ui/ChatMenu'
import { Pressable } from '@/components/ui/Pressable'
import type { ChatGroup } from '@/lib/chat-groups'
import { baseName } from '@/lib/conversation-groups'
import { textDirection } from '@/lib/text-direction'
import { cn } from '@/lib/utils'
import { ArrangeMenuItems } from '../ArrangeMenu'
import { dragProps, HeadingStatus } from '../ConversationGroupHeader'
import type { ReorderHandlers } from '../ConversationSidebar'
import { FolderHoverCard } from '../FolderHoverCard'
import { SnoozeMenuEntry } from '../RowSnooze'
import { GroupMark } from './GroupMark'

/** What a group's menu does with the chats under its heading. */
export interface GroupHeaderActions {
  /** Absent when no new chat can be started from here. */
  onNewChat?: (folder?: string) => void
  onTogglePin?: () => void
  onSettle?: (keyboard: boolean) => void
  onReopen?: (keyboard: boolean) => void
  onSnooze?: (to: { until?: number }, keyboard: boolean) => void
  onArchive: () => void
  onEdit: () => void
  onUngroup: (keyboard: boolean) => void
}

/** Choices of where a new chat starts, at most this many. */
const FOLDERS_SHOWN = 8

export function GroupHeader({
  group,
  count,
  collapsed,
  onToggle,
  narrow = false,
  status,
  pinned,
  settled,
  folders,
  reorder,
  touch = false,
  actions,
}: {
  group: ChatGroup
  /** The chats under the heading. */
  count: number
  collapsed: boolean
  onToggle: () => void
  narrow?: boolean
  /** The most urgent status inside, which a folded heading shows for the count. */
  status?: (iconOnly: boolean) => ReactNode
  /** One of its chats is pinned, so it stands under Pinned. */
  pinned: boolean
  /** This heading is under Settled. */
  settled: boolean
  /** The folders its chats run in, for a new one. */
  folders: readonly string[]
  reorder?: ReorderHandlers
  /** With a finger a long press opens the menu, so it drags nothing. */
  touch?: boolean
  actions: GroupHeaderActions
}) {
  const [menuOpen, setMenuOpen] = useState(false)
  /* Where a right-click opened the menu; else it hangs from its ⋯. */
  const [menuAt, setMenuAt] = useState<{ x: number; y: number } | null>(null)
  const { name } = group
  const mark = collapsed ? status?.(true) : null
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: right-click opens the ⋯ menu, which the keyboard reaches by itself.
    <div
      data-chat-group-header={group.id}
      {...dragProps(reorder)}
      draggable={(reorder && !touch) || undefined}
      onContextMenu={(event) => {
        // A portaled menu's events bubble here too; only the line's own count.
        if (!event.currentTarget.contains(event.target as Node)) return
        event.preventDefault()
        setMenuAt(
          event.clientX || event.clientY
            ? { x: event.clientX, y: event.clientY }
            : null,
        )
        setMenuOpen(true)
      }}
      className={cn(
        'conversation-project-header group/project flex w-full min-w-0 items-center gap-0.5 rounded-sm pr-1',
        narrow ? 'min-h-12' : 'min-h-8',
      )}
    >
      {reorder ? <span aria-hidden className="reorder-grip" /> : null}
      <FolderHoverCard
        name={name}
        folders={[]}
        count={count}
        status={mark ? status?.(false) : null}
        disabled={narrow}
        trigger={
          <Pressable
            aria-expanded={!collapsed}
            aria-label={settled ? `${name}, settled, ${count}` : undefined}
            onClick={onToggle}
            className="flex min-w-0 flex-1 items-center gap-2 self-stretch rounded-sm border-0 bg-transparent pl-2.5 text-left font-inter"
          >
            <ChevronRight
              aria-hidden
              className={cn(
                'iii-ui-motion-control size-4 shrink-0 text-ink-ghost transition-transform',
                !collapsed && 'rotate-90',
              )}
            />
            <GroupMark group={group} />
            <span
              dir={textDirection(name)}
              className={cn(
                'min-w-0 flex-1 truncate font-medium text-ink',
                narrow ? 'text-base' : 'text-sm',
              )}
            >
              {name}
            </span>
            {mark ? (
              <HeadingStatus>{mark}</HeadingStatus>
            ) : (
              <span
                data-heading-end=""
                className="shrink-0 text-xs text-ink-faint tabular-nums"
              >
                {count}
              </span>
            )}
          </Pressable>
        }
      />
      <DropdownMenu
        open={menuOpen}
        onOpenChange={(open) => {
          if (open) setMenuAt(null)
          setMenuOpen(open)
        }}
      >
        <Tooltip disabled={narrow}>
          <TooltipTrigger
            render={
              <DropdownMenuTrigger
                aria-label={`more actions for group ${name}`}
                render={
                  <Button
                    variant="quiet"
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
          <TooltipContent side="bottom" sideOffset={8}>
            More
          </TooltipContent>
        </Tooltip>
        <ChatMenuContent
          anchor={
            menuAt
              ? {
                  getBoundingClientRect: () =>
                    new DOMRect(menuAt.x, menuAt.y, 0, 0),
                }
              : undefined
          }
          align={menuAt ? 'start' : 'end'}
          sideOffset={menuAt ? 0 : 6}
          data-row-menu=""
          className="min-w-48"
        >
          {!actions.onNewChat ? null : folders.length > 1 ? (
            <DropdownMenuSub>
              <ChatMenuSubTrigger>
                <SquarePen aria-hidden />
                New chat in group
              </ChatMenuSubTrigger>
              <ChatMenuSubContent className="min-w-48">
                {folders.slice(0, FOLDERS_SHOWN).map((folder) => (
                  <ChatMenuItem
                    key={folder}
                    title={folder}
                    onClick={() => actions.onNewChat?.(folder)}
                  >
                    <FolderGlyph />
                    <span className="truncate">{baseName(folder)}</span>
                  </ChatMenuItem>
                ))}
              </ChatMenuSubContent>
            </DropdownMenuSub>
          ) : (
            <ChatMenuItem onClick={() => actions.onNewChat?.(folders[0])}>
              <SquarePen aria-hidden />
              New chat in group
            </ChatMenuItem>
          )}
          {actions.onTogglePin ? (
            <ChatMenuItem onClick={actions.onTogglePin}>
              {pinned ? <PinOff aria-hidden /> : <Pin aria-hidden />}
              {pinned ? 'Unpin group' : 'Pin group'}
            </ChatMenuItem>
          ) : null}
          {actions.onSettle ? (
            <ChatMenuItem
              onClick={(event) => actions.onSettle?.(event.detail === 0)}
            >
              <Check aria-hidden />
              Settle group
            </ChatMenuItem>
          ) : null}
          {actions.onReopen ? (
            <ChatMenuItem
              onClick={(event) => actions.onReopen?.(event.detail === 0)}
            >
              <RotateCcw aria-hidden />
              Reopen group
            </ChatMenuItem>
          ) : null}
          <SnoozeMenuEntry onSnooze={actions.onSnooze} noun="group" />
          <ArrangeMenuItems
            move={reorder}
            onToggleArchive={actions.onArchive}
            noun="group"
          />
          <DropdownMenuSeparator className="my-1.5" />
          <ChatMenuItem onClick={actions.onEdit}>
            <Pencil aria-hidden />
            Edit group
          </ChatMenuItem>
          <ChatMenuItem
            onClick={(event) => actions.onUngroup(event.detail === 0)}
          >
            <X aria-hidden />
            Ungroup
          </ChatMenuItem>
        </ChatMenuContent>
      </DropdownMenu>
    </div>
  )
}
