/**
 * From T3 Code (apps/web/src/components/chat/ThreadRelationshipsControl.tsx
 * at 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the row is a file of its own; side chats are the last group
 * of the one list, not a list beside it; and every chat shows its own under it.
 *
 * Left out, since iii has nothing like it: linked environments, workflow
 * groups, context transfers, the subagents panel, "Disconnect agent session"
 * and threads hidden from view. Merging a fork back has a marked place in
 * `LineageRow`.
 */
import { Plus } from '@iii-workers/icons'
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import type { ItemMenuEntry } from '../context-items-rows'
import { type LineageActions, LineageRow } from './LineageRow'
import { type Lineage, lineageRowKind } from './lineage-tree'
import {
  THREAD_DETAILS_PANEL_ICON_CLASS,
  THREAD_DETAILS_PANEL_ROW_CLASS,
} from './threadDetailsPanelStyles'
import {
  type ThreadRelationshipTreeRow,
  type ThreadShell,
  threadRelationshipRowStatus,
} from './threadRelationships'
import { useThreadTitle } from './use-thread-title'

const THREAD_LINEAGE_INITIAL_COUNT = 6
const THREAD_LINEAGE_PAGE_COUNT = 12
/** Deeper chats stop moving right, so a title keeps room in a narrow pane. */
const MAX_INDENTED_DEPTH = 6

function ThreadLineageRowList({
  label,
  nested,
  hiddenCount,
  onShowMore,
  children,
}: {
  label: string
  nested: boolean
  hiddenCount: number
  onShowMore: () => void
  children: ReactNode
}) {
  const listRef = useRef<HTMLUListElement>(null)
  const showMore = () => {
    const exhausting = hiddenCount <= THREAD_LINEAGE_PAGE_COUNT
    onShowMore()
    // The button unmounts on the final page; focus the list so focus isn't dropped.
    if (exhausting) listRef.current?.focus({ preventScroll: true })
  }
  return (
    <>
      <ul
        ref={listRef}
        tabIndex={-1}
        aria-label={label}
        className={cn(
          'm-0 list-none p-0 outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50',
          !nested && 'max-h-96 overflow-y-auto',
        )}
      >
        {children}
      </ul>
      {hiddenCount > 0 ? (
        <Pressable
          onClick={showMore}
          className={THREAD_DETAILS_PANEL_ROW_CLASS}
        >
          <Plus aria-hidden className={THREAD_DETAILS_PANEL_ICON_CLASS} />
          Show {Math.min(hiddenCount, THREAD_LINEAGE_PAGE_COUNT)} more
        </Pressable>
      ) : null}
    </>
  )
}

function ThreadLineageGroup({
  label,
  rows,
  nested = false,
  children,
}: {
  label: string
  rows: readonly ThreadRelationshipTreeRow[]
  nested?: boolean
  children: (row: ThreadRelationshipTreeRow) => ReactNode
}) {
  const [visibleCount, setVisibleCount] = useState(THREAD_LINEAGE_INITIAL_COUNT)
  if (rows.length === 0) return null
  return (
    <ThreadLineageRowList
      label={label}
      nested={nested}
      hiddenCount={Math.max(0, rows.length - visibleCount)}
      onShowMore={() =>
        setVisibleCount((count) => count + THREAD_LINEAGE_PAGE_COUNT)
      }
    >
      {rows.slice(0, visibleCount).map((row) => (
        <li key={row.threadId}>{children(row)}</li>
      ))}
    </ThreadLineageRowList>
  )
}

/** The agents under a listed one that this tab has not loaded. */
function UnloadedAgents({
  threadId,
  count,
}: {
  threadId: string
  count: number
}) {
  // A deleted chat can't be opened.
  if (useThreadTitle(threadId, null).gone) return null
  return (
    <p
      data-lineage-unloaded={threadId}
      className="ps-6 pe-2 py-1.5 font-inter text-xs text-ink-faint"
    >
      {count} more {count === 1 ? 'agent' : 'agents'} under it. Open it to see{' '}
      {count === 1 ? 'it' : 'them'}.
    </p>
  )
}

export interface ThreadRelationshipsPanelProps {
  lineage: Lineage
  /** Opens a chat beside this one. */
  onOpenConversation: (sessionId: string) => void
  /** What this conversation's own side chats can do; the engine has them. */
  sideChats?: {
    onOpen: (id: string) => void
    onKeep: (id: string) => void
    onDelete: (id: string) => void
  }
  /** "Show in conversation", for a chat whose start is in the transcript. */
  showEntries?: (thread: ThreadShell) => readonly ItemMenuEntry[]
}

export function ThreadRelationshipsPanel({
  lineage,
  onOpenConversation,
  sideChats,
  showEntries,
}: ThreadRelationshipsPanelProps) {
  // The chat this list opened last keeps the selected wash.
  const [openId, setOpenId] = useState<string | null>(null)
  const { graph, rows, truncated, unloaded } = lineage

  // The rows keep one object of actions, which calls what is current.
  const latest = useRef({ onOpenConversation, sideChats, showEntries })
  useEffect(() => {
    latest.current = { onOpenConversation, sideChats, showEntries }
  })
  const actions = useMemo<LineageActions>(
    () => ({
      open: ({ threadId, own }) => {
        // This conversation's own side chats open in the pane's side-chat view.
        if (own) {
          latest.current.sideChats?.onOpen(threadId)
          return
        }
        setOpenId(threadId)
        latest.current.onOpenConversation(threadId)
      },
      keep: (threadId) => latest.current.sideChats?.onKeep(threadId),
      remove: (threadId) => latest.current.sideChats?.onDelete(threadId),
      showEntries: (thread) => latest.current.showEntries?.(thread) ?? [],
    }),
    [],
  )

  if (rows.length === 0) {
    return (
      <p className="px-2 py-1.5 font-inter text-xs text-ink-faint">
        No related chats yet. “Side chat” on a reply, or New, starts one.
      </p>
    )
  }

  const renderRelationshipRow = (row: ThreadRelationshipTreeRow): ReactNode => {
    const { threadId } = row
    const thread = graph.nodes.get(threadId)?.thread ?? null
    const kind = lineageRowKind(lineage, row)
    const more = unloaded.get(threadId)
    return (
      <>
        <LineageRow
          threadId={threadId}
          kind={kind}
          own={kind === 'side' && row.depth === 1 && sideChats !== undefined}
          thread={thread}
          status={threadRelationshipRowStatus(graph, row)}
          current={openId === threadId}
          actions={actions}
        />
        {row.children.length > 0 ? (
          <div className={cn(row.depth <= MAX_INDENTED_DEPTH && 'ps-4')}>
            <ThreadLineageGroup
              nested
              label={`Under ${thread?.title ?? 'this chat'}`}
              rows={row.children}
            >
              {renderRelationshipRow}
            </ThreadLineageGroup>
          </div>
        ) : null}
        {more ? <UnloadedAgents threadId={threadId} count={more} /> : null}
      </>
    )
  }

  const ofKind = (...kinds: string[]) =>
    rows.filter((row) => kinds.includes(lineageRowKind(lineage, row)))
  return (
    <div className="flex min-w-0 flex-col">
      <ThreadLineageGroup
        label="Parent and forks"
        rows={ofKind('parent', 'fork')}
      >
        {(row) => renderRelationshipRow(row)}
      </ThreadLineageGroup>
      <ThreadLineageGroup label="Agents" rows={ofKind('subagent')}>
        {(row) => renderRelationshipRow(row)}
      </ThreadLineageGroup>
      <ThreadLineageGroup label="Side chats" rows={ofKind('side')}>
        {(row) => renderRelationshipRow(row)}
      </ThreadLineageGroup>
      {truncated ? (
        <p className="px-2 py-1.5 font-inter text-xs text-ink-faint">
          This family is too large to list whole.
        </p>
      ) : null}
    </div>
  )
}
