/**
 * From T3 Code (apps/web/src/components/chat/ThreadRelationshipsControl.tsx
 * at 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the row is a file of its own; side chats are the last group
 * of the one list, not a list beside it; every chat shows its own under it,
 * finished agents folded at each level; and no row moves while the list is in
 * use.
 *
 * Left out, since iii has nothing like it: linked environments, workflow
 * groups, context transfers, the subagents panel, "Disconnect agent session"
 * and threads hidden from view. Merging a fork back has a marked place in
 * `LineageRow`.
 */
import { Bot, ChevronDown, Plus } from '@iii-workers/icons'
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Pressable } from '@/components/ui/Pressable'
import { StatusPanel } from '@/components/ui/StatusPanel'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import { useHarnessCatalog } from '@/lib/harnesses'
import { openMentionSession } from '@/lib/mentions/open-session'
import { cn } from '@/lib/utils'
import type { ItemMenuEntry } from '../context-items-rows'
import { helperSummary } from './helper-summary'
import { type LineageActions, LineageRow } from './LineageRow'
import { type Lineage, lineageRowKind, lineageRows } from './lineage-tree'
import { placeRows } from './places'
import { openPlaceOf, resolveSideThreadOpenTarget } from './sideThread'
import {
  THREAD_DETAILS_PANEL_ICON_CLASS,
  THREAD_DETAILS_PANEL_ROW_CLASS,
} from './threadDetailsPanelStyles'
import {
  type ThreadRelationshipTreeRow,
  type ThreadShell,
  threadRelationshipRowStatus,
} from './threadRelationships'
import { useHeldPlaces } from './use-held-places'
import { useStopSubagent } from './use-stop-subagent'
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
  fold = false,
  nested = false,
  children,
}: {
  label: string
  rows: readonly ThreadRelationshipTreeRow[]
  /** Under a header that names it, and closed until somebody opens it. */
  fold?: boolean
  nested?: boolean
  children: (row: ThreadRelationshipTreeRow) => ReactNode
}) {
  const [expanded, setExpanded] = useState(!fold)
  const [visibleCount, setVisibleCount] = useState(THREAD_LINEAGE_INITIAL_COUNT)
  if (rows.length === 0) return null
  const all = lineageRows(rows)
  const limitedCount = all.filter(
    ({ edge }) => edge.status === 'limited',
  ).length
  const failedCount = all.filter(({ edge }) => edge.status === 'failed').length
  return (
    <div>
      {fold ? (
        <Pressable
          className={THREAD_DETAILS_PANEL_ROW_CLASS}
          aria-expanded={expanded}
          onClick={() => setExpanded((open) => !open)}
        >
          <Bot aria-hidden className={THREAD_DETAILS_PANEL_ICON_CLASS} />
          <span className="min-w-0 flex-1 truncate">{label}</span>
          {limitedCount > 0 ? (
            <span className="shrink-0 text-meta font-normal text-warn">
              {limitedCount} limited
            </span>
          ) : null}
          {failedCount > 0 ? (
            <span className="shrink-0 text-meta font-normal text-alert-strong">
              {failedCount} failed
            </span>
          ) : null}
          {expanded ? null : (
            <span className="shrink-0 text-xs font-normal text-ink-faint tabular-nums">
              {all.length}
            </span>
          )}
          <ChevronDown
            aria-hidden
            className={cn(
              THREAD_DETAILS_PANEL_ICON_CLASS,
              'motion-safe:transition-transform',
              !expanded && '-rotate-90',
            )}
          />
        </Pressable>
      ) : null}
      {expanded ? (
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
      ) : null}
    </div>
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
      {count === 0
        ? '\u00a0'
        : `${count} more ${count === 1 ? 'agent' : 'agents'} under it. Open it to see ${count === 1 ? 'it' : 'them'}.`}
    </p>
  )
}

export interface ThreadRelationshipsPanelProps {
  lineage: Lineage
  /** Opens a chat beside this one. */
  onOpenConversation: (sessionId: string) => void
  /** A chat was opened in the main chat, not through `onOpenConversation`. */
  onOpenedInMain?: () => void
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
  onOpenedInMain,
  sideChats,
  showEntries,
}: ThreadRelationshipsPanelProps) {
  // The chat this list opened last keeps the selected wash.
  const [openId, setOpenId] = useState<string | null>(null)
  const { graph, rows, truncated, unloaded } = lineage
  const listRef = useRef<HTMLDivElement>(null)
  const stop = useStopSubagent(graph)
  const catalog = useHarnessCatalog(useKnownChatCapabilities().harnesses)
  const { places, holding, holdProps, update } = useHeldPlaces(rows, listRef)
  // A line that comes or goes moves every row under it: not while the list is
  // in use. What it says stays live.
  const summary = useMemo(() => helperSummary(lineage), [lineage])
  const [summed, setSummed] = useState(summary !== null)
  if (!holding && summed !== (summary !== null)) setSummed(summary !== null)
  const unloadedKey = [...unloaded.keys()].join('\n')
  const [noted, setNoted] = useState(unloadedKey)
  if (!holding && noted !== unloadedKey) setNoted(unloadedKey)
  const notes = useMemo(() => new Set(noted.split('\n')), [noted])

  // The rows keep one object of actions, which calls what is current.
  const latest = useRef({
    onOpenConversation,
    onOpenedInMain,
    sideChats,
    showEntries,
  })
  useEffect(() => {
    latest.current = {
      onOpenConversation,
      onOpenedInMain,
      sideChats,
      showEntries,
    }
  })
  const { stop: stopSubagent } = stop
  const actions = useMemo<LineageActions>(
    () => ({
      open: ({ threadId, kind, own }, intent) => {
        const target = resolveSideThreadOpenTarget({
          preference: openPlaceOf(kind),
          intent,
        })
        // Without a main chat to change, it opens beside.
        if (target === 'main' && openMentionSession(threadId)) {
          latest.current.onOpenedInMain?.()
          return
        }
        // This conversation's own side chats open in the pane's side-chat view.
        if (own) {
          latest.current.sideChats?.onOpen(threadId)
          return
        }
        setOpenId(threadId)
        latest.current.onOpenConversation(threadId)
      },
      stop: (threadId) => void stopSubagent(threadId),
      keep: (threadId) => latest.current.sideChats?.onKeep(threadId),
      remove: (threadId) => latest.current.sideChats?.onDelete(threadId),
      showEntries: (thread) => latest.current.showEntries?.(thread) ?? [],
    }),
    [stopSubagent],
  )

  if (rows.length === 0) {
    return (
      <p className="px-2 py-1.5 font-inter text-xs text-ink-faint">
        No related chats yet. “Side chat” on a reply, or New, starts one.
      </p>
    )
  }

  // Inside an open "Previous agents" everything is finished: no fold in a fold.
  const renderRelationshipRow = (
    row: ThreadRelationshipTreeRow,
    finished = false,
  ): ReactNode => {
    const { threadId } = row
    const below = placeRows(row.children, places, { flat: finished })
    const thread = graph.nodes.get(threadId)?.thread ?? null
    const kind = lineageRowKind(lineage, row)
    return (
      <>
        <LineageRow
          threadId={threadId}
          kind={kind}
          own={kind === 'side' && row.depth === 1 && sideChats !== undefined}
          thread={thread}
          status={threadRelationshipRowStatus(graph, row)}
          catalog={catalog}
          parentWorkingDir={
            graph.nodes.get(row.fromThreadId)?.thread?.conversation
              ?.workingDir ?? null
          }
          current={openId === threadId}
          stopping={stop.stopping.has(threadId)}
          actions={actions}
        />
        {row.children.length > 0 ? (
          <div className={cn(row.depth <= MAX_INDENTED_DEPTH && 'ps-4')}>
            <ThreadLineageGroup
              nested
              label={`Under ${thread?.title ?? 'this chat'}`}
              rows={below.current}
            >
              {(child) => renderRelationshipRow(child, finished)}
            </ThreadLineageGroup>
            <ThreadLineageGroup
              fold
              nested
              label="Previous agents"
              rows={below.previous}
            >
              {(child) => renderRelationshipRow(child, true)}
            </ThreadLineageGroup>
          </div>
        ) : null}
        {notes.has(threadId) ? (
          <UnloadedAgents
            threadId={threadId}
            count={unloaded.get(threadId) ?? 0}
          />
        ) : null}
      </>
    )
  }

  const { current, previous } = placeRows(rows, places)
  const arrived = lineageRows(rows).filter(
    ({ threadId }) => !places.has(threadId),
  ).length
  const ofKind = (...kinds: string[]) =>
    current.filter((row) => kinds.includes(lineageRowKind(lineage, row)))
  return (
    <div ref={listRef} className="flex min-w-0 flex-col" {...holdProps}>
      {summed ? (
        <p
          className="truncate px-2 py-1.5 font-inter text-xs text-ink-faint"
          title={summary ?? undefined}
        >
          {summary ?? '\u00a0'}
        </p>
      ) : null}
      <ThreadLineageGroup
        label="Parent and forks"
        rows={ofKind('parent', 'fork')}
      >
        {(row) => renderRelationshipRow(row)}
      </ThreadLineageGroup>
      <ThreadLineageGroup label="Agents" rows={ofKind('subagent')}>
        {(row) => renderRelationshipRow(row)}
      </ThreadLineageGroup>
      <ThreadLineageGroup fold label="Previous agents" rows={previous}>
        {(row) => renderRelationshipRow(row, true)}
      </ThreadLineageGroup>
      <ThreadLineageGroup label="Side chats" rows={ofKind('side')}>
        {(row) => renderRelationshipRow(row)}
      </ThreadLineageGroup>
      {/* Last, so it moves no row: the list is held while it is in use. */}
      {arrived > 0 ? (
        <Pressable className={THREAD_DETAILS_PANEL_ROW_CLASS} onClick={update}>
          <Plus aria-hidden className={THREAD_DETAILS_PANEL_ICON_CLASS} />
          Show {arrived} new
        </Pressable>
      ) : null}
      {stop.error ? (
        <StatusPanel
          variant="alert"
          role="alert"
          className="mx-2 mt-1"
          headline="Could not stop the agent"
          detail={stop.error}
          action={
            <Button variant="secondary" onClick={stop.dismiss}>
              Dismiss
            </Button>
          }
        />
      ) : null}
      {truncated ? (
        <p className="px-2 py-1.5 font-inter text-xs text-ink-faint">
          This family is too large to list whole.
        </p>
      ) : null}
    </div>
  )
}
