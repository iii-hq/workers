import uiClasses from '@iii-dev/console-ui/ui-classes'
import {
  ChevronRight,
  CircleAlert,
  Loader2,
  MessageSquare,
  Plus,
} from '@iii-workers/icons'
import { useVirtualizer } from '@tanstack/react-virtual'
import {
  type CSSProperties,
  type DragEvent,
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import {
  measureRowSlot,
  observeNonEmptyRect,
  rowsWithSpacers,
  windowedRowIndexes,
} from '@/components/chat/transcript-window'
import { UsageFooter } from '@/components/chat/UsageFooter'
import { ProjectMenu } from '@/components/projects/ProjectMenu'
import { Button } from '@/components/shadcn/button'
import { Pressable } from '@/components/ui/Pressable'
import { Skeleton } from '@/components/ui/Skeleton'
import { useChatListInEngine } from '@/hooks/use-chat-list-in-engine'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import type { SingleConversations } from '@/hooks/use-single-conversations'
import { useUnsentRows, useUnsentTexts } from '@/hooks/use-unsent-rows'
import type { ChatProject } from '@/lib/backend/projects'
import { hideSideChats } from '@/lib/chat-aside'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import { moveBeside, useChatListArrangement } from '@/lib/chat-list-arrangement'
import type { ConversationDetailsDraft } from '@/lib/conversation-details'
import {
  ARCHIVED_GROUP_KEY,
  type ConversationGroup,
  type ConversationGrouping,
  capProjectRoots,
  groupConversationRoots,
  isProjectGroupKey,
  NO_PROJECT_GROUP_KEY,
  noProjectRowFolder,
  normalizeProjectPath,
  PINNED_GROUP_KEY,
  PROJECT_ROOTS_SHOWN,
} from '@/lib/conversation-groups'
import {
  buildConversationTree,
  type ConvNode,
  flattenConversationTree,
  isInactiveToggle,
} from '@/lib/conversation-tree'
import {
  type ConversationListView,
  DEFAULT_CONVERSATION_LIST_VIEW,
  effectiveConversationKind,
  filterConversationsByKind,
  parseConversationListView,
  sortConversationRoots,
} from '@/lib/conversation-view'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { harnessEntry, useHarnessCatalog } from '@/lib/harnesses'
import { useNeedsYou } from '@/lib/needs-you'
import { NEUTRAL_SURFACE } from '@/lib/neutral-surface'
import { usePinnedConversations } from '@/lib/pinned-conversations'
import { useUndoNotice } from '@/lib/undo-offers'
import { cn } from '@/lib/utils'
import type { Conversation } from '@/types/chat'
import { ArrangeMenuItems, GroupArrangeMenu } from './ArrangeMenu'
import {
  ChatListChips,
  ChatListPageHeader,
  ChatListSidebarHeader,
} from './ChatListHeader'
import { ChatSearch } from './ChatSearch'
import { ConversationFilterMenu } from './ConversationFilterMenu'
import { ConversationGroupHeader } from './ConversationGroupHeader'
import { ConversationRow } from './ConversationRow'
import { UndoNotice } from './UndoNotice'
import { UnreadPinned } from './UnreadPinned'
import { UnsentChatRow } from './UnsentChatRow'
import { useUndoableList } from './use-undoable-list'
import './conversation-tree.css'

interface ConversationSidebarProps {
  conversations: Conversation[]
  activeId: string | null
  /** The list is the whole narrow page: its own header, chips, tall rows and
   *  a floating New chat. On a phone it is the chat's root screen. */
  narrow?: boolean
  /** That page stands beside the open chat, so the list marks which it is. */
  split?: boolean
  /** The host's collapse toggle sits at the right end of the header (a
   *  PageSidebar with no title row), which stops short of it. */
  toggleGutter?: boolean
  onCreate?: () => void
  /** Back from the narrow page to the open chat. A phone's list is the root
   *  and has nowhere to close to. */
  onClose?: () => void
  /** Browse for a folder to remember in the folder catalogue. */
  onAddProject?: () => void
  onImport?: () => void
  /** Above the usage footer; above the chats on the narrow page. */
  notice?: ReactNode
  /** The first page of chats is on its way. */
  loading?: boolean
  /** The chats could not be read. */
  loadError?: string | null
  onRetryLoad?: () => void
  /** Start a chat scoped to a project folder — a project header's plus. */
  onCreateInProject?: (path: string) => void
  onSelect: (id: string) => void
  /** Add the next page of older chats; absent once every chat is listed. */
  onLoadMore?: () => Promise<void>
  /** Reads the pinned chats the list doesn't hold; absent until it was read. */
  single?: SingleConversations
  onRename: (id: string, title: string) => void
  onRemove: (id: string) => void
  /** Discard a chat that was written but never sent. */
  onDiscardDraft?: (id: string, keyboard: boolean) => void
  /**
   * The engine's chat projects (chat-projects §1.3.1); absent on an engine
   * without them, where Project groups by folder as before.
   */
  chatProjects?: readonly ChatProject[]
  /**
   * The stack's launch folder, where a chat started without a folder runs.
   * Under No project, a chat elsewhere shows its folder above its title; one
   * here does not (it has no folder of its own).
   */
  defaultFolder?: string | null
  /** Save "Conversation details" for a row. */
  onSaveDetails?: (id: string, draft: ConversationDetailsDraft) => Promise<void>
  /** "Move to project" in a row's menu. */
  onMoveToProject?: (id: string, projectId: string) => Promise<void>
  /** Show the details' "Let the agent keep it up to date" switch. */
  agentSwitch?: boolean
  /** "New project", next to New chat. */
  onNewProject?: () => void
  /** "Edit project" from a project's menu. */
  onEditProject?: (projectId: string) => void
  /** Chats whose last turn finished while the reader was elsewhere. */
  finishedUnseen?: ReadonlySet<string>
}

const TREE_COLLAPSED_KEY = 'iii-chat-tree-collapsed'
/** Parents whose inactive sub-agents the reader chose to show. */
const INACTIVE_SHOWN_KEY = 'iii-chat-tree-inactive-shown'
const GROUPS_COLLAPSED_KEY = 'iii-chat-groups-collapsed'
const LIST_VIEW_KEY = 'iii-chat-list-view'
/** Where a phone's list was scrolled to. An open chat takes the list's place
 *  there, and going back must not start at the top again. */
let pageScrollTop = 0

/** The drag payload of a pinned chat being rearranged. */
const DRAG_MIME = 'application/x-iii-chat-list-item'
/** The drag scope of the project headers themselves. */
const GROUPS_SCOPE = '__groups__'
/** Collapse-set entries that mean the opposite: an archived section opened. */
const OPEN_PREFIX = 'open:'

/** What a row or header needs to be rearranged by drag and by its menu. */
export interface ReorderHandlers {
  dragging: boolean
  dropEdge?: 'before' | 'after'
  onDragStart: (event: DragEvent<HTMLDivElement>) => void
  onDragOver: (event: DragEvent<HTMLDivElement>) => void
  onDrop: (event: DragEvent<HTMLDivElement>) => void
  onDragEnd: () => void
  onMove: (step: -1 | 1) => void
  canMoveUp: boolean
  canMoveDown: boolean
}

/** Rows kept mounted past each edge of the list's viewport. Rows are cheap. */
const LIST_OVERSCAN_ROWS = 12
/** `.iii-ui-tree`'s gap: a spacer is a flex child, so it brings one itself. */
const LIST_GAP_PX = 1

/** The grouping-only key this view record replaced; read as a fallback. */
const LEGACY_GROUPING_KEY = 'iii-chat-grouping'
/**
 * Set once the reader picks a grouping on this device. Until then an engine
 * with chat projects groups by Project (chat-projects §1.3.1).
 */
const GROUPING_CHOSEN_KEY = 'iii-chat-grouping-chosen'

function loadGroupingChosen(): boolean {
  try {
    return window.localStorage.getItem(GROUPING_CHOSEN_KEY) === '1'
  } catch {
    return false
  }
}

function saveGroupingChosen(): void {
  try {
    window.localStorage.setItem(GROUPING_CHOSEN_KEY, '1')
  } catch {
    // best-effort persistence
  }
}

function loadStringSet(storageKey: string): Set<string> {
  if (typeof window === 'undefined') return new Set()
  try {
    const raw = window.localStorage.getItem(storageKey)
    if (!raw) return new Set()
    const arr = JSON.parse(raw)
    return Array.isArray(arr)
      ? new Set(arr.filter((x): x is string => typeof x === 'string'))
      : new Set()
  } catch {
    return new Set()
  }
}

function persistStringSet(storageKey: string, set: Set<string>): void {
  if (typeof window === 'undefined') return
  try {
    window.localStorage.setItem(storageKey, JSON.stringify([...set]))
  } catch {
    // best-effort persistence
  }
}

function loadListView(): ConversationListView {
  if (typeof window === 'undefined') return DEFAULT_CONVERSATION_LIST_VIEW
  try {
    const raw = window.localStorage.getItem(LIST_VIEW_KEY)
    return parseConversationListView(
      raw ? JSON.parse(raw) : undefined,
      window.localStorage.getItem(LEGACY_GROUPING_KEY),
    )
  } catch {
    return DEFAULT_CONVERSATION_LIST_VIEW
  }
}

export function ConversationSidebar({
  conversations,
  activeId,
  narrow = false,
  split = false,
  toggleGutter = false,
  onCreate,
  onClose,
  onAddProject,
  onImport,
  notice,
  loading = false,
  loadError,
  onRetryLoad,
  onCreateInProject,
  onSelect,
  onLoadMore,
  single,
  onRename,
  onRemove,
  onDiscardDraft,
  chatProjects,
  defaultFolder,
  onSaveDetails,
  onMoveToProject,
  agentSwitch = false,
  onNewProject,
  onEditProject,
  finishedUnseen,
}: ConversationSidebarProps) {
  const live = useConversationsCtxOptional()?.backend.id === 'real'
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY) && narrow
  useChatListInEngine(live)
  const needsYou = useNeedsYou(live)
  const undoing = useUndoNotice() !== null
  const [searching, setSearching] = useState(false)

  /* Per-node tree collapse state, persisted so a folded sub-agent subtree
 stays folded across reloads. Default expanded. */
  const [collapsedNodes, setCollapsedNodes] = useState<Set<string>>(() =>
    loadStringSet(TREE_COLLAPSED_KEY),
  )
  useEffect(() => {
    persistStringSet(TREE_COLLAPSED_KEY, collapsedNodes)
  }, [collapsedNodes])

  /* A parent lists only its live sub-agents; the inactive ones fold behind
     "Show N inactive", remembered per parent once opened. */
  const [inactiveShown, setInactiveShown] = useState<Set<string>>(() =>
    loadStringSet(INACTIVE_SHOWN_KEY),
  )
  useEffect(() => {
    persistStringSet(INACTIVE_SHOWN_KEY, inactiveShown)
  }, [inactiveShown])
  const toggleInactive = useCallback((parentId: string) => {
    setInactiveShown((prev) => {
      const next = new Set(prev)
      if (next.has(parentId)) next.delete(parentId)
      else next.add(parentId)
      return next
    })
  }, [])

  /* Section collapse state. Group keys carry their mode, so one set covers
 both groupings without either overwriting the other. */
  const [collapsedGroups, setCollapsedGroups] = useState<Set<string>>(() =>
    loadStringSet(GROUPS_COLLAPSED_KEY),
  )
  useEffect(() => {
    persistStringSet(GROUPS_COLLAPSED_KEY, collapsedGroups)
  }, [collapsedGroups])

  /* Kinds shown, grouping and order — one record, one Clear filters. */
  const [view, setView] = useState<ConversationListView>(loadListView)
  /* Project is the default grouping while the engine has projects and the
     reader has not picked one on this device. */
  const [groupingChosen, setGroupingChosen] = useState(loadGroupingChosen)
  const projectsMode = chatProjects !== undefined
  const defaultGrouping: ConversationGrouping =
    projectsMode && (chatProjects?.length ?? 0) > 0
      ? 'project'
      : DEFAULT_CONVERSATION_LIST_VIEW.grouping
  /* Group by Harness needs an engine that runs chats on harnesses; on
 another, a saved choice falls back to the default. */
  const harnessesAvailable = useKnownChatCapabilities().harnesses
  const harnessCatalog = useHarnessCatalog(harnessesAvailable)
  const chosenGrouping =
    view.grouping === 'harness' && !harnessesAvailable
      ? defaultGrouping
      : view.grouping
  const grouping: ConversationGrouping = groupingChosen
    ? chosenGrouping
    : defaultGrouping
  const effectiveView = useMemo(() => ({ ...view, grouping }), [view, grouping])
  const viewDefaults = useMemo(
    () => ({ ...DEFAULT_CONVERSATION_LIST_VIEW, grouping: defaultGrouping }),
    [defaultGrouping],
  )
  const changeView = useCallback(
    (next: ConversationListView) => {
      if (next.grouping !== grouping) {
        saveGroupingChosen()
        setGroupingChosen(true)
      }
      setView(next)
    },
    [grouping],
  )
  /* Chat projects showing every root, past the first three. */
  const [projectsExpanded, setProjectsExpanded] = useState<Set<string>>(
    () => new Set(),
  )
  const toggleProjectExpanded = useCallback((key: string) => {
    setProjectsExpanded((prev) => {
      const next = new Set(prev)
      if (next.has(key)) next.delete(key)
      else next.add(key)
      return next
    })
  }, [])
  const pins = usePinnedConversations()
  const { pinned: savedPinned, movePin } = pins

  const filing = useChatListArrangement()
  const { arrangement, archivedChats, archivedGroups, moveRow, moveGroup } =
    filing
  const undoable = useUndoableList(pins, filing)

  /* Pinned chats, a project's chats and the projects themselves rearrange by
 drag, each within its own scope (a pin never lands among a project's chats).
 A drag can end anywhere (outside the list, with Escape), and the window
 hears every end, so neither outlives it. */
  const [drag, setDrag] = useState<{ scope: string; id: string } | null>(null)
  const [drop, setDrop] = useState<{
    id: string
    place: 'before' | 'after'
  } | null>(null)
  useEffect(() => {
    if (!drag) return
    const reset = () => {
      setDrag(null)
      setDrop(null)
    }
    window.addEventListener('dragend', reset)
    window.addEventListener('drop', reset)
    return () => {
      window.removeEventListener('dragend', reset)
      window.removeEventListener('drop', reset)
    }
  }, [drag])
  /* What a keyboard move did, for a screen reader: the drag shows it. */
  const [moveAnnouncement, setMoveAnnouncement] = useState('')
  /* Moves glide for a moment after they land (FLIP, below). */
  const animateMovesUntil = useRef(0)
  const glide = useCallback(() => {
    animateMovesUntil.current = performance.now() + 400
  }, [])

  /* While a drag hovers a target, the list already shows the order it would
 make: the rows part for the dragged one, so where it lands is never a guess.
 Only the drop saves it. */
  const dragPreview = useRef<{
    scope: string
    order: readonly string[]
  } | null>(null)
  const dragMove = useRef<
    | ((
        id: string,
        targetId: string,
        place: 'before' | 'after',
        onScreen?: readonly string[],
      ) => void)
    | null
  >(null)
  const onListDragOver = (event: DragEvent<HTMLDivElement>) => {
    if (drag) event.preventDefault()
  }
  const onListDrop = (event: DragEvent<HTMLDivElement>) => {
    if (!drag) return
    event.preventDefault()
    if (drop && dragPreview.current?.scope === drag.scope) {
      glide()
      dragMove.current?.(
        drag.id,
        drop.id,
        drop.place,
        dragPreview.current.order,
      )
    }
    setDrag(null)
    setDrop(null)
  }
  const preview = useMemo(
    () =>
      drag && drop && dragPreview.current?.scope === drag.scope
        ? {
            scope: drag.scope,
            order: moveBeside(
              dragPreview.current.order,
              drag.id,
              drop.id,
              drop.place,
            ),
          }
        : null,
    [drag, drop],
  )
  const pinned = useMemo(
    () =>
      preview?.scope === PINNED_GROUP_KEY
        ? new Set(preview.order)
        : savedPinned,
    [preview, savedPinned],
  )
  const shownArrangement = useMemo(
    () =>
      !preview || preview.scope === PINNED_GROUP_KEY
        ? arrangement
        : preview.scope === GROUPS_SCOPE
          ? { ...arrangement, groupOrder: preview.order }
          : {
              ...arrangement,
              rowOrder: {
                ...arrangement.rowOrder,
                [preview.scope]: preview.order,
              },
            },
    [arrangement, preview],
  )
  const reorderFor = useCallback(
    (
      scope: string,
      id: string,
      order: readonly { id: string; title: string }[],
      /** `onScreen`: the order the move is made from, when it is not the
       *  one on screen now (a drop, whose preview already moved it). */
      move: (
        id: string,
        targetId: string,
        place: 'before' | 'after',
        onScreen?: readonly string[],
      ) => void,
    ): ReorderHandlers => {
      return {
        canMoveUp: order[0]?.id !== id,
        canMoveDown: order.at(-1)?.id !== id,
        onMove: (step) => {
          const index = order.findIndex((entry) => entry.id === id)
          const target = order[index + step]
          if (index === -1 || !target) return
          glide()
          move(id, target.id, step < 0 ? 'before' : 'after')
          setMoveAnnouncement(
            `Moved ${order[index].title} to position ${index + step + 1} of ${order.length}`,
          )
        },
        dragging: drag?.scope === scope && drag.id === id,
        onDragStart: (event) => {
          event.stopPropagation()
          event.dataTransfer.effectAllowed = 'move'
          event.dataTransfer.setData(DRAG_MIME, id)
          dragPreview.current = { scope, order: order.map((e) => e.id) }
          dragMove.current = move
          // After the browser has taken the drag image: the slot look would
          // otherwise be what follows the pointer.
          requestAnimationFrame(() => setDrag({ scope, id }))
        },
        onDragOver: (event) => {
          if (drag?.scope !== scope) return
          event.preventDefault()
          event.stopPropagation()
          event.dataTransfer.dropEffect = 'move'
          // Over the dragged item itself (it has moved under the pointer):
          // keep the place it was shown at.
          if (id === drag.id) return
          const box = event.currentTarget.getBoundingClientRect()
          const place =
            event.clientY < box.top + box.height / 2 ? 'before' : 'after'
          setDrop((current) =>
            current?.id === id && current.place === place
              ? current
              : { id, place },
          )
        },
        // The list itself saves the drop (onListDrop): a drop in the hairline
        // between two rows lands there, not on either row.
        onDrop: (event) => {
          event.preventDefault()
        },
        onDragEnd: () => {
          setDrag(null)
          setDrop(null)
        },
      }
    },
    [drag, glide],
  )
  useEffect(() => {
    if (typeof window === 'undefined') return
    try {
      window.localStorage.setItem(LIST_VIEW_KEY, JSON.stringify(view))
    } catch {
      // best-effort persistence
    }
  }, [view])

  const toggleNode = useCallback((id: string) => {
    setCollapsedNodes((prev) => {
      const next = new Set(prev)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
  }, [])

  /* Archived sections start folded, so their entry in the set means open. */
  const toggleGroup = useCallback((key: string, archived = false) => {
    const entry = archived ? OPEN_PREFIX + key : key
    setCollapsedGroups((prev) => {
      const next = new Set(prev)
      if (next.has(entry)) next.delete(entry)
      else next.add(entry)
      return next
    })
  }, [])
  const isFolded = useCallback(
    (group: { key: string; archived?: boolean }) =>
      group.archived
        ? !collapsedGroups.has(OPEN_PREFIX + group.key)
        : collapsedGroups.has(group.key),
    [collapsedGroups],
  )

  /* What was written and never sent leads the list, whatever it is filtered
 or grouped by. */
  const unsent = useUnsentRows(conversations, activeId)
  const unsentText = useUnsentTexts(conversations, activeId)

  /* A chat joins the list itself on its first send. The kind filter runs on the flat
 list before the tree is built, judging each row by its root's kind, so
 hiding a kind hides whole subtrees and search matches inside them alike. */
  const started = useMemo(
    // A side chat (and what it spawned) lives in its conversation's side
    // panel until it is kept.
    () => hideSideChats(conversations.filter((c) => !c.draft)),
    [conversations],
  )
  const visible = useMemo(
    () => filterConversationsByKind(started, view.kinds),
    [started, view.kinds],
  )
  const byId = useMemo(
    () => new Map(conversations.map((c) => [c.id, c])),
    [conversations],
  )
  /* Pinned chats show however old they are, so the ones the list doesn't hold
     are read by themselves. Also when no older page is left: a side chat that
     was kept is on none. */
  useEffect(() => {
    single?.read([...savedPinned].filter((id) => !byId.has(id)))
  }, [single, savedPinned, byId])
  const unreadPinned = (single?.unread ?? []).filter(
    (id) => savedPinned.has(id) && !byId.has(id),
  ).length
  /* A row wears its kind only when the list mixes kinds; with one kind on
 show the tag would just repeat the filter. */
  const tagKinds = view.kinds.length > 1

  /* Finding a chat by name is the palette's job (the Search row opens it);
 the list itself always shows the whole tree. */
  const roots = useMemo<ConvNode[]>(
    () => sortConversationRoots(buildConversationTree(visible), view.sort),
    [visible, view.sort],
  )

  /* What the Archived header counts: its chats and its projects. */
  const archivedCount = useMemo(() => {
    const groups = groupConversationRoots(
      roots,
      grouping,
      0,
      pinned,
      projectsMode ? chatProjects : undefined,
      arrangement,
    ).filter((group) => group.archived)
    return groups.reduce(
      (total, group) =>
        total + (group.key === ARCHIVED_GROUP_KEY ? group.roots.length : 1),
      0,
    )
  }, [roots, grouping, pinned, projectsMode, chatProjects, arrangement])

  /* `Date.now()` is read here rather than held in state: the bucket a chat
 falls into is only ever read beside its own relative timestamp, which the
 row computes the same way, and both refresh on the next conversation
 update. */
  const sections = useMemo(
    () =>
      groupConversationRoots(
        roots,
        grouping,
        Date.now(),
        pinned,
        projectsMode ? chatProjects : undefined,
        shownArrangement,
      )
        // An archived project shows only inside an opened Archived section.
        .filter(
          (group) =>
            !group.archived ||
            group.key === ARCHIVED_GROUP_KEY ||
            !isFolded({ key: ARCHIVED_GROUP_KEY, archived: true }),
        )
        .map((group) => {
          const folded = isFolded(group)
          // A chat project lists its 3 newest roots, then "N more".
          const capped =
            group.chatProject && !group.archived
              ? capProjectRoots(
                  group.roots,
                  projectsExpanded.has(group.key),
                  activeId,
                )
              : { shown: group.roots, hidden: 0 }
          return {
            group,
            count:
              group.key === ARCHIVED_GROUP_KEY
                ? archivedCount
                : group.roots.length,
            hidden: folded ? 0 : capped.hidden,
            rows: folded
              ? []
              : flattenConversationTree(
                  capped.shown,
                  collapsedNodes,
                  inactiveShown,
                  activeId,
                ),
          }
        }),
    [
      roots,
      grouping,
      projectsMode,
      chatProjects,
      projectsExpanded,
      isFolded,
      shownArrangement,
      archivedCount,
      collapsedNodes,
      inactiveShown,
      activeId,
      pinned,
    ],
  )
  /* The flat list has one section and no header to collapse it by — unless
 pins split it, when both halves need naming. */
  const headers = grouping !== 'none' || pinned.size > 0
  /* Once any row carries a sub-agent caret at its end, every row keeps that
 column so timestamps and actions line up down the list. */
  const caretColumn = sections.some((section) =>
    section.rows.some((row) => !isInactiveToggle(row) && row.hasChildren),
  )

  /* The filter hides every chat: the list says that, and not that each
     project is empty. */
  const filteredOut =
    started.length > 0 && sections.every(({ count }) => count === 0)
  /* Until the chats are read, nobody knows that a project has none. */
  const unread = loading || Boolean(loadError)
  const listsSections = !filteredOut && !(unread && started.length === 0)

  /* Windowed: only the rows around the viewport are mounted, in normal flow,
 with a spacer for each run of the others. Sections are flattened for it, and
 a row is its own child of the list. The active row stays, as does the last
 one focused, which covers its menu and rename dialog: their focus reaches it
 through the portal. A dragged row stays too, or its dragend never fires. No
 ResizeObserver means no layout to window against (SSR, jsdom), so every row
 renders. */
  const windowed = typeof ResizeObserver !== 'undefined'
  const items = useMemo(
    () => [
      ...unsent.map((draft) => ({
        kind: 'unsent' as const,
        key: draft.conversation.id,
        draft,
      })),
      ...(listsSections ? sections : []).flatMap(
        ({ group, count, rows, hidden }) => {
          // A project folder heads its own chats; date buckets stay labels.
          const project =
            Boolean(group.chatProject) ||
            (group.key.startsWith('project:') &&
              group.key !== NO_PROJECT_GROUP_KEY)
          const folded = isFolded(group)
          const expanded = projectsExpanded.has(group.key)
          return [
            ...(headers
              ? [
                  {
                    kind: 'header' as const,
                    key: `header:${group.key}`,
                    group,
                    count,
                    project,
                  },
                ]
              : []),
            ...rows.map((row) => ({
              kind: 'row' as const,
              // Not by section: a chat changing bucket keeps its menu or dialog.
              key: isInactiveToggle(row)
                ? `inactive:${row.parentId}`
                : row.conversation.id,
              row,
              group,
              project,
            })),
            // An empty chat project still shows one row under its header.
            ...(group.chatProject &&
            !folded &&
            group.roots.length === 0 &&
            !unread &&
            !group.archived
              ? [
                  {
                    kind: 'empty' as const,
                    key: `empty:${group.key}`,
                    group,
                    project,
                  },
                ]
              : []),
            // "N more" past a project's first three roots; "Show less" after.
            ...(group.chatProject &&
            !folded &&
            !group.archived &&
            (hidden > 0 ||
              (expanded && group.roots.length > PROJECT_ROOTS_SHOWN))
              ? [
                  {
                    kind: 'more' as const,
                    key: `more:${group.key}`,
                    group,
                    project,
                    hidden,
                    expanded,
                  },
                ]
              : []),
          ]
        },
      ),
    ],
    [
      unsent,
      sections,
      listsSections,
      unread,
      headers,
      isFolded,
      projectsExpanded,
    ],
  )
  const [focusedKey, setFocusedKey] = useState<string | null>(null)
  const heldIndexes = useMemo(() => {
    const held = new Set<number>()
    items.forEach((item, index) => {
      if (item.key === focusedKey) {
        // Its neighbors stay as tab stops, so the keyboard walk goes on from it.
        held.add(index - 1)
        held.add(index)
        held.add(index + 1)
      }
      if (item.kind !== 'row' || isInactiveToggle(item.row)) return
      const { id } = item.row.conversation
      if (id === activeId || id === drag?.id) held.add(index)
    })
    return held
  }, [items, focusedKey, activeId, drag])
  const listRef = useRef<HTMLDivElement>(null)
  const getItemKey = useCallback(
    (index: number) => items[index]?.key ?? index,
    [items],
  )
  const estimateItem = useCallback(
    (index: number) => {
      // The heights of conversation-tree.css, and the list's 1px gap.
      const item = items[index]
      if (item?.kind === 'header') return narrow ? 45 : 43
      if (
        item?.kind === 'more' ||
        item?.kind === 'empty' ||
        (item?.kind === 'row' &&
          (isInactiveToggle(item.row) || item.row.depth > 0))
      )
        return narrow ? 45 : 33
      return narrow ? 67 : 51
    },
    [items, narrow],
  )
  // A changed list's range still comes from the old offset, so a section moving
  // up would unmount the rows in view. They stay for that commit, for the browser
  // to anchor on; the scroll it makes then moves the window to them.
  const viewedRowsRef = useRef<{
    items: typeof items
    keys: ReadonlySet<string>
  }>({ items, keys: new Set() })
  const carriedIndexes =
    viewedRowsRef.current.items === items
      ? []
      : items.flatMap((item, index) =>
          viewedRowsRef.current.keys.has(item.key) ? [index] : [],
        )
  const virtualizer = useVirtualizer<HTMLElement, HTMLDivElement>({
    enabled: windowed,
    count: items.length,
    getScrollElement: () => listRef.current,
    getItemKey,
    estimateSize: estimateItem,
    overscan: LIST_OVERSCAN_ROWS,
    initialRect: { width: 0, height: windowed ? window.innerHeight : 0 },
    initialOffset: () => (phone ? pageScrollTop : 0),
    observeElementRect: observeNonEmptyRect,
    measureElement: measureRowSlot,
    rangeExtractor: (range) =>
      windowedRowIndexes(range, {
        opening: false,
        frozen: null,
        pinned: [...heldIndexes, ...carriedIndexes],
      }),
  })
  // The browser's scroll anchoring already holds the rows in view when one above
  // them changes; correcting too would move them by twice that.
  virtualizer.shouldAdjustScrollPositionOnItemSizeChange = () => false
  const virtualItems = windowed ? virtualizer.getVirtualItems() : null
  useLayoutEffect(() => {
    const list = listRef.current
    if (phone && !searching && list) list.scrollTop = pageScrollTop
  }, [phone, searching])
  useLayoutEffect(() => {
    const list = listRef.current
    if (windowed && list && viewedRowsRef.current.items !== items) {
      // The browser has anchored the carried rows by now. The library only hears
      // of that scroll from its event, and a render before it would mount the
      // window at the old offset again: a blank frame, and the rows coming back
      // without their anchor. Tell it now, and move the window in this commit.
      const before = virtualizer.range
      virtualizer.scrollOffset = list.scrollTop
      const after = virtualizer.calculateRange()
      if (
        after?.startIndex !== before?.startIndex ||
        after?.endIndex !== before?.endIndex
      ) {
        virtualizer.options.onChange?.(virtualizer, false)
      }
    }
    const range = virtualizer.range
    viewedRowsRef.current = {
      items,
      keys: new Set(
        range
          ? items
              .slice(range.startIndex, range.endIndex + 1)
              .map((item) => item.key)
          : [],
      ),
    }
  })

  const renderRow = ({
    row,
    group,
    project,
  }: Extract<(typeof items)[number], { kind: 'row' }>) => {
    if (isInactiveToggle(row)) {
      return (
        <InactiveToggle
          depth={row.depth}
          inactive={row.inactive}
          expanded={row.expanded}
          onToggle={() => toggleInactive(row.parentId)}
        />
      )
    }
    const { conversation: c, depth, hasChildren } = row
    return (
      <ConversationRow
        conversation={c}
        active={c.id === activeId}
        depth={depth}
        hasChildren={hasChildren}
        caretColumn={caretColumn}
        kind={tagKinds ? effectiveConversationKind(c, byId) : undefined}
        treeCollapsed={collapsedNodes.has(c.id)}
        onToggleTree={() => toggleNode(c.id)}
        onSelect={() => onSelect(c.id)}
        onRename={(title) => onRename(c.id, title)}
        onRemove={() => onRemove(c.id)}
        onSaveDetails={
          onSaveDetails ? (draft) => onSaveDetails(c.id, draft) : undefined
        }
        projects={projectsMode ? chatProjects : undefined}
        onMoveToProject={
          onMoveToProject && projectsMode
            ? (projectId) => onMoveToProject(c.id, projectId)
            : undefined
        }
        agentSwitch={agentSwitch}
        conversations={conversations}
        finishedUnseen={finishedUnseen?.has(c.id) ?? false}
        unsentText={unsentText.get(c.id)}
        needsYou={needsYou.get(c.id)}
        narrow={narrow}
        showFolder={!project || !namesFolder(group, c)}
        pinned={pinned.has(c.id)}
        onTogglePin={group.archived ? undefined : () => undoable.pin(c.id)}
        archived={depth === 0 && archivedChats.has(c.id)}
        // Under No project, a chat with a folder says which: nothing else
        // in the list shows it.
        folder={noProjectRowFolder(group, row, defaultFolder) ?? undefined}
        onToggleArchive={depth === 0 ? () => undoable.archive(c.id) : undefined}
        reorder={
          depth === 0 &&
          !group.archived &&
          group.roots.length > 1 &&
          (group.key === PINNED_GROUP_KEY || isProjectGroupKey(group.key))
            ? reorderFor(
                group.key,
                c.id,
                group.roots.map((n) => ({
                  id: n.conversation.id,
                  title: n.conversation.title,
                })),
                group.key === PINNED_GROUP_KEY
                  ? movePin
                  : (id, targetId, place, onScreen) =>
                      moveRow(
                        group.key,
                        onScreen ?? group.roots.map((n) => n.conversation.id),
                        id,
                        targetId,
                        place,
                      ),
              )
            : undefined
        }
      />
    )
  }

  /* The projects on screen, in order: the scope header moves step through. */
  const projectOrder = sections
    .filter(({ group }) => !group.archived && isProjectGroupKey(group.key))
    .map(({ group }) => ({ id: group.key, title: group.label }))
  const projectKeys = projectOrder.map((entry) => entry.id)

  const renderHeader = (
    item: Extract<(typeof items)[number], { kind: 'header' }>,
  ) => {
    const { group } = item
    const archivable = isProjectGroupKey(group.key)
    const reorder =
      archivable && !group.archived && projectOrder.length > 1
        ? reorderFor(
            GROUPS_SCOPE,
            group.key,
            projectOrder,
            (id, targetId, place, onScreen) =>
              moveGroup(onScreen ?? projectKeys, id, targetId, place),
          )
        : undefined
    const arrange = archivable
      ? {
          move: reorder,
          archived: archivedGroups.has(group.key),
          onToggleArchive: () => undoable.archiveProject(group.key),
        }
      : undefined
    const harness = group.harnessId
      ? harnessEntry(harnessCatalog, group.harnessId)
      : undefined
    return (
      <ConversationGroupHeader
        label={harness?.name ?? group.label}
        title={group.title}
        count={item.count}
        harness={harness}
        collapsed={isFolded(group)}
        onToggle={() => toggleGroup(group.key, group.archived)}
        narrow={narrow}
        project={item.project}
        glyph={
          group.key === PINNED_GROUP_KEY
            ? 'pinned'
            : group.key === ARCHIVED_GROUP_KEY
              ? 'archived'
              : undefined
        }
        chatProject={group.chatProject}
        archived={group.archived}
        reorder={reorder}
        onCreateIn={group.archived ? undefined : onCreateInProject}
        menu={
          group.chatProject ? (
            <ProjectMenu
              project={group.chatProject}
              // As the list counts a project: its conversations, not the
              // subagents nested under them (spec §1.3.2, P11).
              conversationCount={group.roots.length}
              narrow={narrow}
              onNewConversation={() => {
                const folder = group.chatProject?.folders[0]
                if (folder) onCreateInProject?.(folder)
              }}
              onEdit={() =>
                group.chatProject && onEditProject?.(group.chatProject.id)
              }
              arrange={
                arrange ? (
                  <ArrangeMenuItems {...arrange} noun="project" />
                ) : null
              }
            />
          ) : arrange && item.project ? (
            <GroupArrangeMenu
              label={group.label}
              narrow={narrow}
              {...arrange}
            />
          ) : undefined
        }
        onCreate={
          item.project && group.title && onCreateInProject && !group.archived
            ? () => onCreateInProject(group.title as string)
            : undefined
        }
      />
    )
  }

  /* FLIP: a row that moved (a drag parting the list, a drop, Move up/down)
 glides from where it was instead of jumping. Offsets are read in the list's
 own coordinates, so scrolling never counts as a move; only moves during a
 drag or just after one animate. */
  const flipOffsets = useRef(new Map<string, number>())
  useLayoutEffect(() => {
    const list = listRef.current
    if (!list) return
    const origin = list.getBoundingClientRect().top - list.scrollTop
    const animate =
      (drag !== null || performance.now() < animateMovesUntil.current) &&
      !window.matchMedia('(prefers-reduced-motion: reduce)').matches
    const next = new Map<string, number>()
    for (const el of list.querySelectorAll<HTMLElement>('[data-flip-key]')) {
      const key = el.dataset.flipKey ?? ''
      const top = el.getBoundingClientRect().top - origin
      next.set(key, top)
      const before = flipOffsets.current.get(key)
      if (animate && before !== undefined && Math.abs(before - top) > 1) {
        el.animate(
          [
            { transform: `translateY(${before - top}px)` },
            { transform: 'none' },
          ],
          { duration: 200, easing: 'cubic-bezier(0.23, 1, 0.32, 1)' },
        )
      }
    }
    flipOffsets.current = next
  })

  const renderItem = (item: (typeof items)[number], index: number) => (
    <div
      key={item.key}
      data-flip-key={item.key}
      ref={windowed ? virtualizer.measureElement : undefined}
      data-index={index}
      onFocusCapture={() => setFocusedKey(item.key)}
    >
      {item.kind === 'unsent' ? (
        <UnsentChatRow
          {...item.draft}
          active={item.key === activeId}
          projects={chatProjects}
          narrow={narrow}
          onSelect={() => onSelect(item.key)}
          onDiscard={
            onDiscardDraft && ((keyboard) => onDiscardDraft(item.key, keyboard))
          }
        />
      ) : item.kind === 'empty' ? (
        <div className={cn(uiClasses.treeItem, 'conversation-project-empty')}>
          <span className={uiClasses.treeItemLabel}>No conversations yet</span>
        </div>
      ) : item.kind === 'more' ? (
        <Pressable
          className={cn(uiClasses.treeItem, 'conversation-project-more')}
          aria-expanded={item.expanded}
          onClick={() => toggleProjectExpanded(item.group.key)}
        >
          <span className={uiClasses.treeItemLabel}>
            {item.expanded ? 'Show less' : `${item.hidden} more`}
          </span>
        </Pressable>
      ) : item.kind === 'header' ? (
        renderHeader(item)
      ) : (
        renderRow(item)
      )}
    </div>
  )

  const options = (
    <ConversationFilterMenu
      view={effectiveView}
      onViewChange={changeView}
      narrow={narrow}
      phone={phone}
      defaults={viewDefaults}
      harnesses={harnessesAvailable}
      onImport={onImport}
    />
  )
  /* New project picks its folder, so with projects an Add folder would be a
 second way to the same place. */
  const add =
    onNewProject && projectsMode
      ? { label: 'New project' as const, onClick: onNewProject }
      : onAddProject
        ? { label: 'Add folder' as const, onClick: onAddProject }
        : undefined

  if (narrow && searching) {
    return (
      <div
        className={cn(
          'flex min-h-0 flex-1 flex-col bg-background font-inter',
          NEUTRAL_SURFACE,
        )}
      >
        <ChatSearch
          conversations={conversations}
          live={live}
          onSelect={(id) => {
            setSearching(false)
            onSelect(id)
          }}
          onCancel={() => setSearching(false)}
        />
      </div>
    )
  }

  const nothing = items.length === 0
  return (
    <div
      className={cn(
        'flex min-h-0 flex-1 flex-col font-inter',
        // A page of its own stands on the canvas, not on a sidebar's grey.
        narrow && 'bg-background',
        NEUTRAL_SURFACE,
      )}
    >
      {narrow ? (
        <>
          <ChatListPageHeader
            phone={phone}
            onSearch={() => setSearching(true)}
            onClose={phone ? undefined : onClose}
            options={options}
          />
          <ChatListChips
            conversations={conversations}
            view={effectiveView}
            onViewChange={changeView}
            add={add}
          />
        </>
      ) : (
        <ChatListSidebarHeader
          toggleGutter={toggleGutter}
          options={options}
          add={add}
          onCreate={onCreate}
        />
      )}

      <div role="status" className="sr-only">
        {moveAnnouncement}
      </div>
      {single ? (
        <UnreadPinned
          count={unreadPinned}
          reading={single.readingUnread}
          onRetry={single.readUnread}
        />
      ) : null}
      <div className="relative flex min-h-0 flex-1 flex-col">
        {/* biome-ignore lint/a11y/noStaticElementInteractions: the drop zone of the rows' own drag, which the menus' Move up / Move down mirror for the keyboard. */}
        <div
          ref={listRef}
          onScroll={
            phone
              ? (event) => {
                  pageScrollTop = event.currentTarget.scrollTop
                }
              : undefined
          }
          onDragOver={onListDragOver}
          onDrop={onListDrop}
          className={cn(
            'flex min-h-0 flex-1 flex-col overflow-y-auto overscroll-contain',
            // The page's last row clears the floating New chat.
            narrow ? 'pt-1 pb-20' : 'conversation-list-scroll px-2 py-1',
          )}
        >
          {narrow && notice ? <div className="px-4 pb-2">{notice}</div> : null}
          {loadError && onRetryLoad ? (
            <LoadFailed
              error={loadError}
              narrow={narrow}
              onRetry={onRetryLoad}
            />
          ) : null}
          {items.length > 0 ? (
            <div
              className={cn(uiClasses.tree, 'conversation-tree shrink-0')}
              data-narrow={narrow || undefined}
              data-split={split || undefined}
            >
              {virtualItems
                ? rowsWithSpacers(
                    virtualItems,
                    virtualizer.getTotalSize(),
                    (index) => renderItem(items[index], index),
                    (key, slot) => (
                      <div
                        key={key}
                        aria-hidden="true"
                        data-list-spacer=""
                        style={{ height: Math.max(0, slot - LIST_GAP_PX) }}
                      />
                    ),
                  )
                : items.map(renderItem)}
            </div>
          ) : null}
          {loading && nothing ? (
            <LoadingChats narrow={narrow} />
          ) : loadError && started.length === 0 ? null : filteredOut ? (
            <div
              className={cn(
                'flex flex-col items-start gap-3 py-5 text-ink-faint',
                narrow ? 'px-4 text-base' : 'px-2.5 text-sm',
              )}
            >
              {/* Every chat is hidden by the kind filter, not missing: say
                  so, and put the way back one click away. */}
              No chats match these filters.
              <Button
                variant="secondary"
                size={narrow ? 'touch' : 'sm'}
                onClick={() => changeView(viewDefaults)}
              >
                Clear filters
              </Button>
            </div>
          ) : nothing ? (
            <NoChats narrow={narrow} onImport={onImport} />
          ) : null}
          {/* Below the empty state too: the chats a filter keeps may all be
              older than the listed ones. */}
          {onLoadMore ? (
            <LoadMore narrow={narrow} onLoadMore={onLoadMore} />
          ) : null}
          {narrow ? (
            <div className="mt-auto pt-3">
              <UsageFooter />
            </div>
          ) : null}
        </div>
        {narrow && onCreate && !undoing ? (
          <NewChatPill onCreate={onCreate} />
        ) : null}
      </div>
      <UndoNotice narrow={narrow} />
      {/* Claude Code accounts' week (chat-projects §4.3.3): whenever the
          list shows, on an engine with the whole feature. */}
      {narrow ? null : <UsageFooter notice={notice} />}
    </div>
  )
}

/** The page's one primary action, over the list's end. */
function NewChatPill({ onCreate }: { onCreate: () => void }) {
  return (
    <Pressable
      onClick={onCreate}
      className="absolute right-4 bottom-4 z-10 flex h-12 items-center gap-2 rounded-full bg-primary pr-5 pl-4.5 text-base font-medium text-primary-foreground shadow-floating active:bg-primary/85"
    >
      <Plus aria-hidden className="size-4.5" />
      New chat
    </Pressable>
  )
}

/** Nothing here yet: how a first chat comes to be. */
function NoChats({
  narrow,
  onImport,
}: {
  narrow: boolean
  onImport?: () => void
}) {
  return (
    <div
      className={cn(
        'flex flex-col',
        narrow
          ? 'flex-1 items-center justify-center gap-3 px-8 py-10 text-center'
          : 'items-start gap-3 px-2.5 py-5 text-sm text-ink-faint',
      )}
    >
      {narrow ? (
        <>
          <MessageSquare aria-hidden className="size-6 text-ink-faint" />
          <p className="text-lg font-semibold text-ink">No chats yet</p>
          <p className="text-base text-balance text-ink-faint">
            {onImport
              ? 'Start one with New chat, or bring in your sessions from Claude Code and Codex.'
              : 'Start one with New chat.'}
          </p>
        </>
      ) : (
        'No chats yet. Start one with New chat.'
      )}
      {onImport ? (
        <Button
          variant="secondary"
          size={narrow ? 'touch' : 'sm'}
          onClick={onImport}
        >
          Import chats
        </Button>
      ) : null}
    </div>
  )
}

const LOADING_WIDTHS = ['w-3/5', 'w-4/5', 'w-1/2', 'w-2/3', 'w-3/4', 'w-2/5']

/** The rows that are coming, at their own size. */
function LoadingChats({ narrow }: { narrow: boolean }) {
  return (
    <div role="status" aria-label="Loading conversations…">
      {LOADING_WIDTHS.map((width) => (
        <div
          key={width}
          aria-hidden
          className={cn(
            'flex items-center',
            narrow ? 'h-16.5 gap-3 px-4' : 'h-12.5 gap-2.5 px-2.5',
          )}
        >
          <Skeleton
            className={cn('shrink-0', narrow ? 'size-9' : 'size-4.5')}
          />
          <span className="flex min-w-0 flex-1 flex-col gap-2">
            <span className={cn('flex', width)}>
              <Skeleton className="h-3.5 w-full" />
            </span>
            <Skeleton className="h-3 w-1/3" />
          </span>
        </div>
      ))}
    </div>
  )
}

const LOAD_FAILED = 'Unable to load conversations'

/** The chats could not be read. What was read before stays under it. */
function LoadFailed({
  error,
  narrow,
  onRetry,
}: {
  error: string
  narrow: boolean
  onRetry: () => void
}) {
  return (
    <div
      role="alert"
      className={cn(
        'mb-2 flex shrink-0 flex-col items-start gap-2.5 rounded-xl border border-alert/40 bg-alert-muted p-3.5',
        narrow && 'mx-4',
      )}
    >
      <p className="flex items-center gap-2 text-sm font-medium text-ink">
        <CircleAlert aria-hidden className="size-4 shrink-0 text-alert" />
        {LOAD_FAILED}
      </p>
      {error.startsWith(LOAD_FAILED) ? null : (
        <p className="text-sm wrap-anywhere text-ink-faint">{error}</p>
      )}
      <Button
        variant="secondary"
        size={narrow ? 'touch' : 'sm'}
        onClick={onRetry}
      >
        Try again
      </Button>
    </div>
  )
}

/** Whether a project's heading already says where the chat runs: it has the
 *  one folder, and the chat is in it. */
function namesFolder(
  group: ConversationGroup,
  chat: Pick<Conversation, 'workingDir'>,
): boolean {
  const folders =
    group.chatProject?.folders ?? (group.title ? [group.title] : [])
  return (
    folders.length === 1 &&
    normalizeProjectPath(folders[0]) === normalizeProjectPath(chat.workingDir)
  )
}

/** The end of the list while older chats are left: adds the next page. */
function LoadMore({
  narrow,
  onLoadMore,
}: {
  narrow: boolean
  onLoadMore: () => Promise<void>
}) {
  const [state, setState] = useState<'idle' | 'loading' | 'failed'>('idle')
  const load = async () => {
    setState('loading')
    try {
      await onLoadMore()
      setState('idle')
    } catch {
      setState('failed')
    }
  }
  return (
    <div className="pt-1 pb-2">
      {state === 'failed' ? (
        <p
          role="alert"
          className="px-2.5 py-1 text-center font-inter text-sm text-ink-faint"
        >
          Unable to load more chats. Try again.
        </p>
      ) : null}
      <Button
        variant="quiet"
        size={narrow ? 'touch' : undefined}
        className="w-full"
        disabled={state === 'loading'}
        focusableWhenDisabled
        onClick={() => void load()}
      >
        {state === 'loading' ? (
          <Loader2
            className="animate-spin motion-reduce:animate-none"
            aria-hidden
          />
        ) : null}
        Load more
      </Button>
    </div>
  )
}

/**
 * The fold under a parent's live sub-agents: how many are inactive (done
 * for now; the main agent can start them again), and the way to see them.
 * A short quiet line at the sub-agents' indent, its chevron in their glyph
 * column, on the same guide line as the rows it folds, so it reads as the
 * parent's.
 */
function InactiveToggle({
  depth,
  inactive,
  expanded,
  onToggle,
}: {
  depth: number
  inactive: number
  expanded: boolean
  onToggle: () => void
}) {
  return (
    <Pressable
      className={cn(uiClasses.treeItem, 'conversation-inactive-toggle')}
      style={{ '--iii-ui-tree-depth': depth } as CSSProperties}
      data-depth={depth}
      aria-expanded={expanded}
      aria-label={
        expanded
          ? 'hide inactive sub-agents'
          : `show ${inactive} inactive sub-agents`
      }
      onClick={onToggle}
    >
      <span className="conversation-inactive-toggle__chevron">
        <ChevronRight aria-hidden />
      </span>
      <span className={uiClasses.treeItemLabel}>
        {expanded ? 'Hide inactive' : `${inactive} inactive`}
      </span>
    </Pressable>
  )
}
