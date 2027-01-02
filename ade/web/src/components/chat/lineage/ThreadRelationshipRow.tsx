/**
 * From T3 Code: `renderRelationshipRow` of
 * apps/web/src/components/chat/ThreadRelationshipsControl.tsx at 72387102edd.
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: a component of its own, so another surface can draw the
 * row; the console's tokens and tooltip; the arrow at 16 px, the console's
 * smallest icon, where T3 has 12; the live title of `ChatName`, with "Deleted"
 * for a chat that is gone; and a menu button beside T3's right-click menu, for
 * what iii offers on a row.
 */
import {
  ArrowRight,
  Bot,
  CornerLeftUp,
  EllipsisVertical,
  GitFork,
  Info,
  LoaderCircle,
  MessagesSquare,
  Square,
} from '@iii-workers/icons'
import { useState } from 'react'
import { DialogContent } from '@/components/shadcn/dialog'
import { Dialog, DialogTitle } from '@/components/ui/Dialog'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/DropdownMenu'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import type { ItemMenuEntry } from '../context-items-rows'
import { AgentElapsed, deriveSubagentElapsedMs } from './AgentElapsed'
import type { LineageRowKind } from './lineage-tree'
import { SubagentTooltipContent } from './SubagentTooltipContent'
import {
  openHint,
  type SideThreadOpenIntent,
  sideThreadTrigger,
} from './sideThread'
import { ThreadHoverCard, ThreadHoverCardTrigger } from './ThreadHoverCard'
import {
  type LineageHarness,
  ThreadRelationshipIcon,
  threadRelationshipStatusLabel,
} from './ThreadRelationshipIcon'
import {
  THREAD_DETAILS_PANEL_ICON_CLASS,
  THREAD_DETAILS_PANEL_ROW_CLASS,
} from './threadDetailsPanelStyles'
import type { ThreadShell } from './threadRelationships'
import { useThreadTitle } from './use-thread-title'

const KIND_ICON = {
  parent: CornerLeftUp,
  fork: GitFork,
  side: MessagesSquare,
  subagent: Bot,
} as const

const KIND_WORD: Record<LineageRowKind, string> = {
  parent: 'parent',
  fork: 'fork',
  side: 'side chat',
  subagent: 'agent',
}

export interface ThreadRelationshipRowProps {
  threadId: string
  kind: LineageRowKind
  /** Null for a chat nobody has loaded: its title is read. */
  thread: ThreadShell | null
  status: string | null
  /** Who runs it (`harnessEntry`): a sub-agent's logo, and in its card. */
  harness?: LineageHarness
  /** The folder of the chat it belongs to; its card names another one. */
  parentWorkingDir?: string | null
  /** Its chat is the one opened last from here. */
  current?: boolean
  /** Click and Enter are `primary`; ⌘ or Ctrl, or a middle click, `alternate`. */
  onOpen: (intent: SideThreadOpenIntent) => void
  /** Its chat can be stopped: a button on the row, and in its menu. */
  onStop?: () => void
  /** The stop is on its way. */
  stopping?: boolean
  /** Entries before the row's own "Details", asked for when the menu opens. */
  menu?: () => readonly ItemMenuEntry[]
}

/** One chat of a family. It needs nothing of the list around it. */
export function ThreadRelationshipRow({
  threadId,
  kind,
  thread,
  status,
  harness,
  parentWorkingDir,
  current,
  onOpen,
  onStop,
  stopping = false,
  menu,
}: ThreadRelationshipRowProps) {
  const { title, gone } = useThreadTitle(threadId, thread)
  const [menuOpen, setMenuOpen] = useState(false)
  const [detailsOpen, setDetailsOpen] = useState(false)
  const failed = status === 'failed'
  const statusLabel = gone
    ? 'Deleted'
    : status === null && !thread
      ? null
      : kind === 'subagent' && thread?.needsAnswer
        ? 'Needs you'
        : threadRelationshipStatusLabel(status)
  const count = thread?.messageCount
  const facts = (
    <SubagentTooltipContent
      threadId={threadId}
      thread={thread}
      status={status}
      harness={harness}
      parentWorkingDir={parentWorkingDir}
    />
  )
  const row = (
    <Pressable
      className={THREAD_DETAILS_PANEL_ROW_CLASS}
      aria-label={[
        `${gone ? '' : 'Open '}${thread?.name ? `${thread.name}: ` : ''}${title}`,
        KIND_WORD[kind],
        typeof count === 'number'
          ? `${count} ${count === 1 ? 'message' : 'messages'}`
          : null,
        statusLabel?.toLowerCase(),
      ]
        .filter(Boolean)
        .join(', ')}
      aria-current={current ? 'true' : undefined}
      data-side-chat-row={kind === 'side' ? threadId : undefined}
      disabled={gone}
      {...sideThreadTrigger(onOpen)}
      onContextMenu={(event) => {
        event.preventDefault()
        setMenuOpen(true)
      }}
    >
      <ThreadRelationshipIcon
        harness={kind === 'subagent' ? harness : undefined}
        fallbackIcon={KIND_ICON[kind]}
        status={status}
      />
      <span
        className={cn('min-w-0 flex-1 truncate', gone && 'line-through')}
        dir="auto"
      >
        {thread?.name ? (
          <span className="mr-1.5 text-xs text-ink-faint">{thread.name}</span>
        ) : null}
        {title}
      </span>
      {kind === 'subagent' || gone ? null : (
        <ArrowRight
          aria-hidden
          className="size-4 shrink-0 text-ink-faint opacity-0 group-hover/lineage:opacity-100"
        />
      )}
      <span
        className={cn(
          'min-w-10 shrink-0 text-right text-meta font-normal tabular-nums',
          failed
            ? 'text-alert-strong'
            : status === 'limited'
              ? 'text-warn'
              : 'text-ink-faint',
          // Only the menu takes its place, and not under a finger.
          !gone &&
            'pointer-fine:group-hover/lineage:opacity-0 pointer-fine:group-focus-within/lineage:opacity-0',
          // An open menu keeps its button up after the pointer has left.
          menuOpen && 'pointer-fine:opacity-0',
        )}
      >
        {/* T3 Code's rule: one that failed or waits says so, any other its time. */}
        {kind === 'subagent' &&
        thread &&
        !gone &&
        !failed &&
        status !== 'limited' &&
        status !== 'waiting' &&
        deriveSubagentElapsedMs(thread, 0) !== null ? (
          <AgentElapsed agent={thread} compact />
        ) : (
          statusLabel
        )}
      </span>
    </Pressable>
  )
  return (
    <div
      className="group/lineage relative flex h-control-md items-center rounded-lg pointer-coarse:h-control-touch"
      data-lineage-row={threadId}
      data-lineage-kind={kind}
    >
      {gone ? (
        row
      ) : (
        <ThreadHoverCardTrigger
          card={
            <ThreadHoverCard title={title} footer={openHint(kind)}>
              {facts}
            </ThreadHoverCard>
          }
        >
          {row}
        </ThreadHoverCardTrigger>
      )}
      {gone ? null : (
        <span className="absolute right-1 flex items-center opacity-0 group-hover/lineage:opacity-100 group-focus-within/lineage:opacity-100 has-data-popup-open:opacity-100 pointer-coarse:static pointer-coarse:opacity-100">
          {/* Under a finger only the menu has it: it asks nothing first. */}
          {onStop ? (
            <IconButton
              label={`Stop ${title}`}
              tooltip="Stop agent"
              tooltipSide="left"
              variant="destructive"
              size="xs"
              className="pointer-coarse:hidden"
              disabled={stopping}
              onClick={onStop}
            >
              {stopping ? (
                <LoaderCircle
                  aria-hidden
                  className="motion-safe:animate-spin"
                />
              ) : (
                <Square aria-hidden className="fill-current" />
              )}
            </IconButton>
          ) : null}
          <DropdownMenu open={menuOpen} onOpenChange={setMenuOpen}>
            <DropdownMenuTrigger asChild>
              <IconButton
                label={`Actions for ${title}`}
                tooltip="Actions"
                tooltipSide="left"
                variant="quiet"
                size="xs"
                className="pointer-coarse:size-control-touch"
              >
                <EllipsisVertical aria-hidden />
              </IconButton>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              {(menuOpen ? menu?.() : undefined)?.map((entry) => (
                <DropdownMenuItem key={entry.label} onSelect={entry.onSelect}>
                  {entry.icon}
                  {entry.label}
                </DropdownMenuItem>
              ))}
              {onStop ? (
                <DropdownMenuItem disabled={stopping} onSelect={onStop}>
                  <Square
                    aria-hidden
                    className={THREAD_DETAILS_PANEL_ICON_CLASS}
                  />
                  Stop
                </DropdownMenuItem>
              ) : null}
              {/* The card's facts, where nothing can hover. */}
              <DropdownMenuItem onSelect={() => setDetailsOpen(true)}>
                <Info aria-hidden className={THREAD_DETAILS_PANEL_ICON_CLASS} />
                Details
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </span>
      )}
      <Dialog open={detailsOpen} onOpenChange={setDetailsOpen}>
        <DialogContent className="max-h-[85dvh] overflow-y-auto [--dialog-max-width:28rem]">
          <DialogTitle className="mr-6 break-words" dir="auto">
            {title}
          </DialogTitle>
          {facts}
        </DialogContent>
      </Dialog>
    </div>
  )
}
