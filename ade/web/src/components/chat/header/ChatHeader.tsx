/**
 * From T3 Code (apps/web/src/components/chat/ChatHeader.tsx at d43d9ad183e):
 * the crumbs, the measuring that folds the parent's title, the title's menu
 * and its rename in place. Copyright (c) 2026 T3 Tools Inc., MIT: see
 * ade/NOTICE.
 *
 * Changed for iii: its chats, projects and menus; no guest sharing, workflows
 * or linked machines; the harness's mark before the title and what sets the
 * chat apart behind it; targets of 44px under a finger; F2 renames.
 */
import { CalendarClock, ChevronDown } from '@iii-workers/icons'
import {
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
  type RefObject,
  useEffect,
  useRef,
  useState,
} from 'react'
import { flushSync } from 'react-dom'
import {
  ContextMenu,
  ContextMenuTrigger,
} from '@/components/shadcn/context-menu'
import { DropdownMenu } from '@/components/shadcn/dropdown-menu'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { ConversationMenuItems } from '@/components/sidebar/ConversationMenuItems'
import { ChatMenuContent, ChatMenuItem } from '@/components/ui/ChatMenu'
import { Pressable } from '@/components/ui/Pressable'
import type { ChatProject } from '@/lib/backend/projects'
import { useDisplayedHere } from '@/lib/chat-aside'
import { requestPanelOpen } from '@/lib/panel-context'
import {
  schedulePanelRequest,
  startedByLabel,
  startedByLine,
} from '@/lib/started-by'
import { useExtPages } from '@/lib/ui-slots'
import { cn } from '@/lib/utils'
import type { Conversation } from '@/types/chat'
import { useChatTitle } from '../chat-name/ChatName'
import { resolveChatOrigin } from './chat-origin'
import { HeaderBadge } from './HeaderBadge'
import { OriginCrumb } from './OriginCrumb'
import { ProjectCrumb } from './ProjectCrumb'
import { TouchTarget } from './TouchTarget'
import { useConversationMenu } from './use-conversation-menu'
import {
  WorkspaceBreadcrumb,
  WorkspaceBreadcrumbItem,
  WorkspaceBreadcrumbSeparator,
  WorkspaceBreadcrumbText,
} from './WorkspaceBreadcrumb'

interface ChatHeaderProps {
  conversation: Conversation
  title: string
  project: ChatProject | null
  /** The harness's mark, before the title. */
  mark?: ReactNode
  /** What sets this chat apart, behind the title: "Read-only", its agent. */
  aside?: string | null
  /** The title is the screen's (a phone). */
  prominent?: boolean
  /** A pane pinned to this chat, which can stand beside its parent's. */
  sidePane?: boolean
  onNewChatInProject?: () => void
  onOpenDetails: () => void
  /** Rename in place. Absent: the title only opens its menu. */
  onRename?: (title: string) => void
  onRemove?: (id: string) => void
  /** Where the focus goes when the details close. */
  titleRef: RefObject<HTMLButtonElement | null>
}

const Separator = () => (
  <WorkspaceBreadcrumbSeparator>
    <WorkspaceBreadcrumbText>/</WorkspaceBreadcrumbText>
  </WorkspaceBreadcrumbSeparator>
)

export function ChatHeader({
  conversation,
  title,
  project,
  mark,
  aside,
  prominent = false,
  sidePane = false,
  onNewChatInProject,
  onOpenDetails,
  onRename,
  onRemove,
  titleRef,
}: ChatHeaderProps) {
  const metadata = conversation.sessionMetadata
  const resolved = resolveChatOrigin(conversation)
  const { title: originTitle, gone } = useChatTitle(
    resolved?.sessionId ?? null,
    resolved?.title,
  )
  // Beside its own parent the crumb would name the pane next door.
  const besideOrigin = useDisplayedHere(resolved?.sessionId ?? null) && sidePane
  const origin = originTitle && !besideOrigin ? resolved : null

  // A fork copies `started_by`, so only a chat that came from none has a badge.
  const badgeLabel = resolved ? undefined : startedByLabel(metadata)
  const schedule = schedulePanelRequest(metadata)
  const schedulePage = useExtPages().some((p) => p.id === schedule?.pageId)

  const openSchedule =
    badgeLabel && schedule && schedulePage
      ? () => requestPanelOpen(schedule)
      : undefined

  const containerRef = useRef<HTMLDivElement>(null)
  const [collapsed, setCollapsed] = useState(false)
  const [renaming, setRenaming] = useState(false)
  // biome-ignore lint/correctness/useExhaustiveDependencies: names and the rename field resize the text without resizing the list, so they measure again.
  useEffect(() => {
    const list = containerRef.current?.querySelector('ol')
    if (!list || !origin) return
    const gapOf = (el: Element) =>
      Number.parseFloat(getComputedStyle(el).columnGap) || 0
    const measure = () => {
      const width = Array.from(list.children).reduce(
        (total, item) => {
          const ellipsis = item.querySelector(
            '[data-parent-breadcrumb-ellipsis]',
          )
          let own = gapOf(item) * Math.max(0, item.children.length - 1)
          for (const child of item.children)
            own += child.getBoundingClientRect().width
          for (const label of item.querySelectorAll(
            '[data-slot="workspace-breadcrumb-text"]',
          ))
            if (getComputedStyle(label).maxWidth === 'none')
              own += label.scrollWidth - label.clientWidth
          return total + own - (ellipsis?.getBoundingClientRect().width ?? 0)
        },
        gapOf(list) * (list.children.length - 1),
      )
      setCollapsed(width > list.clientWidth)
    }
    measure()
    const frame = requestAnimationFrame(measure)
    document.fonts?.addEventListener('loadingdone', measure)
    const observer =
      typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(measure)
    observer?.observe(list)
    return () => {
      cancelAnimationFrame(frame)
      document.fonts?.removeEventListener('loadingdone', measure)
      observer?.disconnect()
    }
  }, [
    project?.name,
    title,
    originTitle,
    origin === null,
    aside,
    badgeLabel,
    renaming,
  ])

  const renameSettled = useRef(false)
  const startRename = () => {
    if (!onRename) return
    renameSettled.current = false
    setMenuOpen(false)
    setRenaming(true)
  }
  const closeRename = () => {
    renameSettled.current = true
    flushSync(() => setRenaming(false))
    titleRef.current?.focus({ preventScroll: true })
  }
  /** An empty name, like an unchanged one, keeps the title. */
  const commitRename = (value: string) => {
    const next = value.trim()
    if (next && next !== title) onRename?.(next)
  }
  const handleRenameKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return
    if (event.key === 'Enter') {
      event.preventDefault()
      commitRename(event.currentTarget.value)
      closeRename()
    } else if (event.key === 'Escape') {
      event.preventDefault()
      // Only the rename: not also what Escape does around it.
      event.stopPropagation()
      closeRename()
    }
  }

  const menu = useConversationMenu(conversation, { onOpenDetails, onRemove })
  const [menuOpen, setMenuOpen] = useState(false)
  const [contextOpen, setContextOpen] = useState(false)
  const handleTitleClick = (event: MouseEvent) => {
    // The second click of a double click, and the end of a long press.
    if (event.detail > 1 || contextOpen) return
    setMenuOpen((open) => !open)
  }
  const handleTitleDoubleClick = (event: MouseEvent) => {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
    if ((event.target as Element).closest('[data-thread-title-chevron]')) return
    startRename()
  }

  const titleText = cn(prominent && 'text-base font-semibold')
  const crumbs = (
    <WorkspaceBreadcrumb
      ariaLabel="Chat breadcrumb"
      // Clips what does not fit; the inset keeps the focus rings and
      // the first crumb's touch target whole.
      className="-mx-2 flex-1 overflow-x-clip px-2"
    >
      {project ? (
        <>
          <WorkspaceBreadcrumbItem className="max-w-1/3 shrink">
            <ProjectCrumb project={project} onNewChat={onNewChatInProject} />
          </WorkspaceBreadcrumbItem>
          <Separator />
        </>
      ) : null}
      {origin && originTitle ? (
        <>
          <WorkspaceBreadcrumbItem>
            <OriginCrumb
              origin={origin}
              title={originTitle}
              gone={gone}
              collapsed={collapsed}
              onRemove={onRemove}
            />
          </WorkspaceBreadcrumbItem>
          <Separator />
        </>
      ) : null}
      <WorkspaceBreadcrumbItem current className="min-w-10 flex-1">
        {mark}
        {renaming ? (
          <input
            // biome-ignore lint/a11y/noAutofocus: the person just asked to rename.
            autoFocus
            dir="auto"
            aria-label="Chat title"
            defaultValue={title}
            className={cn(
              'min-w-0 flex-1 rounded-sm bg-transparent text-sm font-medium text-foreground ring-1 ring-ring/50 outline-none ring-inset focus:ring-ring',
              titleText,
            )}
            onBlur={(event) => {
              if (renameSettled.current) return
              // Leaving by a crumb drops the name; every other blur saves it.
              if (
                !(
                  event.relatedTarget instanceof HTMLElement &&
                  event.relatedTarget.closest('[data-abandons-rename]')
                )
              )
                commitRename(event.currentTarget.value)
              setRenaming(false)
            }}
            onFocus={(event) => event.currentTarget.select()}
            onKeyDown={handleRenameKeyDown}
          />
        ) : menu ? (
          <Tooltip disabled={menuOpen || contextOpen}>
            <TooltipTrigger
              render={
                <Pressable
                  ref={titleRef}
                  data-chat-title=""
                  aria-label={`Chat actions for ${title}`}
                  aria-haspopup="menu"
                  aria-expanded={menuOpen}
                  onClick={handleTitleClick}
                  onDoubleClick={handleTitleDoubleClick}
                  onKeyDown={(event) => {
                    if (event.key !== 'F2' || !onRename) return
                    event.preventDefault()
                    startRename()
                  }}
                  className="group/thread-title relative inline-flex min-w-0 max-w-full cursor-pointer items-center gap-1 rounded-sm text-left"
                />
              }
            >
              <TouchTarget />
              <h2 className={cn('min-w-0', titleText)} dir="auto">
                <WorkspaceBreadcrumbText>{title}</WorkspaceBreadcrumbText>
              </h2>
              <ChevronDown
                aria-hidden
                data-thread-title-chevron=""
                className="size-4 shrink-0 text-muted-foreground opacity-0 transition-opacity group-hover/thread-title:opacity-100 group-focus-visible/thread-title:opacity-100 pointer-coarse:hidden"
              />
            </TooltipTrigger>
            <TooltipContent side="bottom">
              <span dir="auto">{title}</span>
            </TooltipContent>
          </Tooltip>
        ) : (
          <h2 className={cn('min-w-0', titleText)} dir="auto" title={title}>
            <WorkspaceBreadcrumbText>{title}</WorkspaceBreadcrumbText>
          </h2>
        )}
        {/* Beside the title only what sets this chat apart: read-only, or
 an agent other than the default. The model is in the composer. */}
        {aside && !renaming ? (
          <span
            className={cn(
              'ml-1 flex min-w-0 shrink-[2] items-center gap-2 text-ink-faint',
              // Beside a narrow pane's buttons an agent's name is cut to
              // nothing; the composer names it too. Read-only has no buttons.
              metadata?.read_only !== true && '@max-[30rem]:hidden',
            )}
          >
            <span className="shrink-0 text-ink-ghost" aria-hidden>
              ·
            </span>
            <WorkspaceBreadcrumbText className="font-normal">
              {aside}
            </WorkspaceBreadcrumbText>
          </span>
        ) : null}
        {badgeLabel && !renaming ? (
          <HeaderBadge
            label={badgeLabel}
            tooltip={startedByLine(metadata) ?? badgeLabel}
            onClick={openSchedule}
          />
        ) : null}
      </WorkspaceBreadcrumbItem>
    </WorkspaceBreadcrumb>
  )

  const items = menu ? (
    <ConversationMenuItems {...menu}>
      {openSchedule ? (
        <ChatMenuItem onClick={openSchedule}>
          <CalendarClock aria-hidden />
          Open schedule
        </ChatMenuItem>
      ) : null}
    </ConversationMenuItems>
  ) : null
  return (
    <>
      <ContextMenu
        open={contextOpen}
        onOpenChange={(open) => {
          if (open) setMenuOpen(false)
          setContextOpen(open)
        }}
        // The rename field keeps the browser's own menu.
        disabled={!menu || renaming}
      >
        <ContextMenuTrigger
          ref={containerRef}
          data-chat-breadcrumb=""
          className="flex min-w-0 flex-1 items-center"
        >
          {crumbs}
        </ContextMenuTrigger>
        <ChatMenuContent
          data-row-menu=""
          className="min-w-44"
          finalFocus={titleRef}
        >
          {items}
        </ChatMenuContent>
      </ContextMenu>
      <DropdownMenu
        open={menuOpen}
        // Not modal: the second click of a double click must reach the title.
        modal={false}
        onOpenChange={(open, details) => {
          // The title's own click opens and closes it: pressing the title is
          // no press outside, and the focus it takes doesn't close it either.
          const { event, reason } = details
          const onTitle = (target: unknown) =>
            target instanceof Node && titleRef.current?.contains(target)
          if (
            !open &&
            ((reason === 'outside-press' && onTitle(event.target)) ||
              (reason === 'focus-out' &&
                onTitle((event as FocusEvent).relatedTarget)))
          ) {
            details.cancel()
            return
          }
          setMenuOpen(open)
        }}
      >
        <ChatMenuContent
          anchor={titleRef}
          data-row-menu=""
          className="min-w-44"
          // A rename that took over keeps the focus in its field.
          finalFocus={() => titleRef.current ?? false}
        >
          {items}
        </ChatMenuContent>
      </DropdownMenu>
    </>
  )
}
