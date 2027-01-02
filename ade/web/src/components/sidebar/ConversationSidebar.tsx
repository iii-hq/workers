import uiClasses from '@iii-dev/console-ui/ui-classes'
import {
  ChevronRight,
  Download,
  Loader2,
  MessageSquareText,
  Plus,
  Search,
  Sidebar,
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
import { IconButton } from '@/components/ui/IconButton'
import { navRowVariants } from '@/components/ui/nav-row'
import { Pressable } from '@/components/ui/Pressable'
import { useMediaQuery } from '@/hooks/use-media-query'
import type { SingleConversations } from '@/hooks/use-single-conversations'
import { useStableActions } from '@/hooks/use-stable-actions'
import { useUnsentRows, useUnsentTexts } from '@/hooks/use-unsent-rows'
import type { ChatProject } from '@/lib/backend/projects'
import { hideSideChats } from '@/lib/chat-aside'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import { moveBeside, useChatListArrangement } from '@/lib/chat-list-arrangement'
import type { ConversationDetailsDraft } from '@/lib/conversation-details'
import {
  ARCHIVED_GROUP_KEY,
  type ConversationGrouping,
  capProjectRoots,
  groupConversationRoots,
  isProjectGroupKey,
  NO_PROJECT_GROUP_KEY,
  PINNED_GROUP_KEY,
} from '@/lib/conversation-groups'
import { listItemSlotPx } from '@/lib/conversation-list-heights'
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
import { harnessEntry, useHarnessCatalog } from '@/lib/harnesses'
import { formatBinding, shortcutPlatform } from '@/lib/keybindings/bindings'
import {
  bindingsFor,
  hoverTitle,
  type KeybindingActionId,
} from '@/lib/keybindings/registry'
import { NEUTRAL_SURFACE } from '@/lib/neutral-surface'
import { requestPaletteOpen } from '@/lib/palette/open-request'
import { usePinnedConversations } from '@/lib/pinned-conversations'
import { shortAge } from '@/lib/short-age'
import { DEFAULT_SIDEBAR_ROW_LAYOUT } from '@/lib/sidebar-row-layout'
import { cn } from '@/lib/utils'
import type { Conversation, ModelOption } from '@/types/chat'
import { ArrangeMenuItems, GroupArrangeMenu } from './ArrangeMenu'
import { ConversationFilterMenu } from './ConversationFilterMenu'
import { ConversationGroupHeader } from './ConversationGroupHeader'
import {
  type ConversationRowContext,
  conversationRowHeight,
  conversationRowViews,
  draftRowView,
  runningSubagentCounts,
  sidebarProviderEntries,
  usedHarnessIds,
} from './conversation-thread'
import {
  type ConversationRowActions,
  ListedConversationRow,
} from './ListedConversationRow'
import { ListedConversations } from './listed-conversations'
import { SidebarDraftRow } from './thread-row/SidebarDraftRow'
import { refuseStrayFiles } from './thread-row/workspaceFileDrop'
import { UndoNotice } from './UndoNotice'
import { UnreadPinned } from './UnreadPinned'
import { useHeldOrder, useIsPicking } from './use-steady-order'
import { useUndoableList } from './use-undoable-list'
import './conversation-tree.css'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

interface ConversationSidebarProps {
  conversations: Conversation[]
  activeId: string | null
  /** Touch-sized rows and always-visible actions when the list is the whole narrow page. */
  narrow?: boolean
  /**
   * The host's collapse toggle sits at the right end of the first row (a
   * PageSidebar with no title row): New chat stops short of it and the
   * rows drop 2px so the two share one centre line.
   */
  toggleGutter?: boolean
  /** Start a conversation — the New chat row at the top of the sidebar. */
  onCreate?: () => void
  /**
   * Close the list when it is the whole narrow page (back to the open chat).
   * Draws the same sidebar glyph the chat header uses to open it, at the end
   * of the New chat row.
   */
  onClose?: () => void
  /** Browse for a folder to remember in the folder catalogue — the Add folder row. */
  onAddProject?: () => void
  /** Import conversations from a file — a quiet action beside the list title. */
  onImport?: () => void
  /** Shows above the usage footer. */
  notice?: ReactNode
  /** Start a chat scoped to a project folder — a project header's plus. */
  onCreateInProject?: (path: string) => void
  onSelect: (id: string) => void
  /** Add the next page of older chats; absent once every chat is listed. */
  onLoadMore?: () => Promise<void>
  /** Reads the pinned chats the list doesn't hold; absent until it was read. */
  single?: SingleConversations
  onRename: (id: string, title: string) => void
  onRemove: (id: string) => void
  /** Discard what a chat holds unsent; one that was never sent goes with it. */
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
  /** "New project", next to New chat. */
  onNewProject?: () => void
  /** "Edit project" from a project's menu. */
  onEditProject?: (projectId: string) => void
  /** Chats whose last turn finished while the reader was elsewhere. */
  finishedUnseen?: ReadonlySet<string>
  /**
   * The rows are the last visit's, saved at this time: they can be opened, and
   * nothing here changes them until the engine has answered.
   */
  savedAt?: number
  /** Failed chats that were opened since. */
  seenFailures?: ReadonlySet<string>
  /** The model catalog, for the names of the chats' models. */
  modelOptions?: readonly ModelOption[]
  /** Files dropped on a chat's row. */
  onDropFiles?: (id: string, files: File[]) => void
}

const TREE_COLLAPSED_KEY = 'iii-chat-tree-collapsed'
/** Parents whose inactive sub-agents the reader chose to show. */
const INACTIVE_SHOWN_KEY = 'iii-chat-tree-inactive-shown'
const GROUPS_COLLAPSED_KEY = 'iii-chat-groups-collapsed'
const LIST_VIEW_KEY = 'iii-chat-list-view'
const rootKey = ({ conversation }: ConvNode) => conversation.id
const groupKey = ({ key }: { key: string }) => key
const always = () => true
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

/**
 * A navigation row at the top of the sidebar (New chat, Search): an icon
 * and a label on a rounded-sm wash that only paints on hover or focus.
 */
const NAV_ROW = cn(
  navRowVariants(),
  'h-auto gap-2.5 rounded-sm px-2.5 font-inter font-medium',
)

/**
 * A row's shortcut, spelled plainly (⌘K, ⌃N) and shown only while the row
 * is hovered or focused: it slides in from the right so the hint reads as
 * an answer to the pointer, not as a second label.
 */
function ShortcutHint({ id }: { id: KeybindingActionId }) {
  const platform = shortcutPlatform()
  const binding = bindingsFor(id, platform)[0]
  if (!binding) return null
  const caps = formatBinding(binding, platform)
  return (
    <span
      aria-hidden
      className="ml-auto shrink-0 translate-x-1 pl-2 font-inter text-meta font-medium text-ink-ghost opacity-0 transition-[opacity,transform] duration-[var(--motion-duration-control)] ease-[var(--motion-ease-standard)] group-hover/row:translate-x-0 group-hover/row:opacity-100 group-focus-visible/row:translate-x-0 group-focus-visible/row:opacity-100"
    >
      {platform === 'mac' ? caps.join('') : caps.join('+')}
    </span>
  )
}

/** The quiet icon buttons beside the list title and along the bottom row. */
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

/** Short, for a narrow list; the whole sentence is on hover. */
function savedWords(at: number): string {
  const age = shortAge(at)
  return age === 'now' ? 'saved' : `saved ${age}`
}

export function ConversationSidebar({
  conversations,
  activeId,
  narrow = false,
  toggleGutter = false,
  onCreate,
  onClose,
  onAddProject,
  onImport,
  notice,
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
  onNewProject,
  onEditProject,
  finishedUnseen,
  savedAt,
  seenFailures,
  modelOptions,
  onDropFiles,
}: ConversationSidebarProps) {
  const saved = savedAt !== undefined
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
  const sortedRoots = useMemo<ConvNode[]>(
    () => sortConversationRoots(buildConversationTree(visible), view.sort),
    [visible, view.sort],
  )
  /* While somebody is about to pick a row, neither the chats nor the sections
 move: sorted by activity, the row would go from under the pointer. */
  const { picking, pickProps } = useIsPicking()
  const roots = useHeldOrder(sortedRoots, {
    held: picking,
    by: useMemo(() => [view.sort], [view.sort]),
    keyOf: rootKey,
    // The open chat that is new is one the person just made.
    placed: useCallback((id: string) => id === activeId, [activeId]),
  })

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
  const sortedGroups = useMemo(
    () =>
      groupConversationRoots(
        roots,
        grouping,
        Date.now(),
        pinned,
        projectsMode ? chatProjects : undefined,
        shownArrangement,
      ),
    [roots, grouping, pinned, projectsMode, chatProjects, shownArrangement],
  )
  const { groupOrder, archivedGroups: filedGroups } = shownArrangement
  const groups = useHeldOrder(sortedGroups, {
    held: picking,
    // Not all of the arrangement: filing one chat away is no wish for another
    // order of the projects.
    by: useMemo(
      () => [grouping, groupOrder, filedGroups],
      [grouping, groupOrder, filedGroups],
    ),
    keyOf: groupKey,
    placed: always,
  })
  const sections = useMemo(
    () =>
      groups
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
      groups,
      projectsExpanded,
      isFolded,
      archivedCount,
      collapsedNodes,
      inactiveShown,
      activeId,
    ],
  )
  /* The flat list has one section and no header to collapse it by — unless
 pins split it, when both halves need naming. */
  const headers = grouping !== 'none' || pinned.size > 0

  /* Windowed: only the rows around the viewport are mounted, in normal flow,
 with a spacer for each run of the others. Sections are flattened for it, and
 a row is its own child of the list. The active row stays, as does the last
 one focused, which covers its menu and rename dialog: their focus reaches it
 through the portal. A dragged row stays too, or its dragend never fires. No
 ResizeObserver means no layout to window against (SSR, jsdom), so every row
 renders. */
  const windowed = typeof ResizeObserver !== 'undefined'
  /* A finger comes first, a trackpad beside it or not: the rows' controls
 stand beside the time. */
  const touch = useMediaQuery('(hover: none)') || narrow
  /* Everything the rows read of the list as a whole keeps its identity while it
 says the same, so a change in one chat draws one row (ListedConversationRow). */
  const usedHarnesses = usedHarnessIds(visible).join('\n')
  const providers = useMemo(
    () =>
      sidebarProviderEntries(
        harnessesAvailable ? harnessCatalog : undefined,
        usedHarnesses.split('\n'),
      ),
    [harnessesAvailable, harnessCatalog, usedHarnesses],
  )
  const rowContext = useMemo<ConversationRowContext>(
    () => ({
      rows: view.rows,
      layout: DEFAULT_SIDEBAR_ROW_LAYOUT,
      projects: projectsMode ? chatProjects : undefined,
      defaultFolder,
      providers,
      models: modelOptions,
      touch,
    }),
    [
      view.rows,
      projectsMode,
      chatProjects,
      defaultFolder,
      providers,
      modelOptions,
      touch,
    ],
  )
  const rowViewOf = useMemo(
    () => conversationRowViews(rowContext),
    [rowContext],
  )
  const runningSubagents = useMemo(
    () => runningSubagentCounts(started),
    [started],
  )
  const items = useMemo(
    () => [
      ...unsent.map((draft, index) => ({
        kind: 'unsent' as const,
        key: draft.conversation.id,
        draft,
        look: draftRowView(draft.conversation, rowContext),
        last: index === unsent.length - 1,
      })),
      ...sections.flatMap(({ group, count, rows, hidden }) => {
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
          ...rows.map((row, position) => ({
            kind: 'row' as const,
            // Not by section: a chat changing bucket keeps its menu or dialog.
            key: isInactiveToggle(row)
              ? `inactive:${row.parentId}`
              : row.conversation.id,
            row,
            group,
            project,
            stacked: project && position > 0,
            look: isInactiveToggle(row)
              ? undefined
              : rowViewOf(row.conversation, {
                  group,
                  underProject: project,
                  depth: row.depth,
                  runningSubagentCount:
                    runningSubagents.get(row.conversation.id) ?? 0,
                }),
          })),
          // An empty chat project still shows one row under its header.
          ...(group.chatProject &&
          !folded &&
          group.roots.length === 0 &&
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
            (expanded &&
              capProjectRoots(group.roots, false, activeId).hidden > 0))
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
      }),
    ],
    [
      unsent,
      sections,
      headers,
      isFolded,
      projectsExpanded,
      activeId,
      rowContext,
      rowViewOf,
      runningSubagents,
    ],
  )
  /* Once a one-line row ends in a sub-agent caret, all of them keep that column
 so their status lines up. A card's caret leads it, and on touch ⋯ ends every
 row, so neither takes a column. */
  const caretColumn =
    !touch &&
    items.some(
      (item) =>
        item.kind === 'row' &&
        !isInactiveToggle(item.row) &&
        item.row.hasChildren &&
        item.look?.variant !== 'card',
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
      const item = items[index]
      if (!item) return 0
      const at = { first: index === 0, narrow }
      if (item.kind === 'unsent')
        return listItemSlotPx(
          { kind: 'draft', height: item.look.height, last: item.last },
          at,
        )
      if (item.kind !== 'row') return listItemSlotPx(item, at)
      const { row, stacked, look } = item
      return isInactiveToggle(row) || !look
        ? listItemSlotPx({ kind: 'toggle', stacked }, at)
        : listItemSlotPx(
            {
              kind: 'row',
              height: conversationRowHeight(row.conversation, look),
              stacked,
            },
            at,
          )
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
  // Rows out of view keep the height they were measured at. When what decides
  // a row's lines changes, forget those: the estimates are right again.
  const linesBy = [
    view.rows,
    grouping,
    touch,
    providers.size > 0,
    projectsMode && chatProjects?.length,
    defaultFolder,
  ].join()
  const measuredBy = useRef(linesBy)
  useLayoutEffect(() => {
    if (measuredBy.current === linesBy) return
    measuredBy.current = linesBy
    virtualizer.measure()
  }, [virtualizer, linesBy])
  const virtualItems = windowed ? virtualizer.getVirtualItems() : null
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

  const rowActions = useStableActions<ConversationRowActions>({
    select: onSelect,
    rename: onRename,
    remove: onRemove,
    saveDetails: async (id, draft) => onSaveDetails?.(id, draft),
    moveToProject: async (id, projectId) => onMoveToProject?.(id, projectId),
    discardDraft: (id, keyboard) => onDiscardDraft?.(id, keyboard),
    dropFiles: (id, files) => onDropFiles?.(id, files),
    toggleTree: toggleNode,
    togglePin: undoable.pin,
    toggleArchive: undoable.archive,
    reorder: (groupKey, id) => {
      const roots = sections.find(({ group }) => group.key === groupKey)?.group
        .roots
      return (
        roots &&
        reorderFor(
          groupKey,
          id,
          roots.map(({ conversation: c }) => ({ id: c.id, title: c.title })),
          groupKey === PINNED_GROUP_KEY
            ? movePin
            : (moved, targetId, place, onScreen) =>
                moveRow(
                  groupKey,
                  onScreen ?? roots.map((n) => n.conversation.id),
                  moved,
                  targetId,
                  place,
                ),
        )
      )
    },
  })
  const saveDetails = onSaveDetails !== undefined
  const moveToProject = onMoveToProject !== undefined && projectsMode
  const discardDraft = !saved && onDiscardDraft !== undefined
  const dropFiles = !saved && onDropFiles !== undefined
  const rowsCan = useMemo(
    () => ({ saveDetails, moveToProject, discardDraft, dropFiles }),
    [saveDetails, moveToProject, discardDraft, dropFiles],
  )

  const renderRow = ({
    row,
    group,
    look,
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
    const reorderable =
      !saved &&
      depth === 0 &&
      !group.archived &&
      group.roots.length > 1 &&
      (group.key === PINNED_GROUP_KEY || isProjectGroupKey(group.key))
    return (
      <ListedConversationRow
        conversation={c}
        actions={rowActions}
        can={rowsCan}
        view={look}
        active={c.id === activeId}
        depth={depth}
        hasChildren={hasChildren}
        caretColumn={caretColumn}
        kind={tagKinds ? effectiveConversationKind(c, byId) : undefined}
        treeCollapsed={collapsedNodes.has(c.id)}
        projects={projectsMode ? chatProjects : undefined}
        finishedUnseen={finishedUnseen?.has(c.id) ?? false}
        failureSeen={seenFailures?.has(c.id) ?? false}
        unsentText={unsentText.get(c.id)}
        pinned={pinned.has(c.id)}
        saved={saved}
        canPin={!saved && !group.archived}
        archived={depth === 0 && archivedChats.has(c.id)}
        reorderIn={reorderable ? group.key : undefined}
        dragging={drag?.scope === group.key && drag.id === c.id}
        canMoveUp={reorderable && group.roots[0].conversation.id !== c.id}
        canMoveDown={
          reorderable && group.roots.at(-1)?.conversation.id !== c.id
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
    const archivable = isProjectGroupKey(group.key) && !saved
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
        chatProject={group.chatProject}
        archived={group.archived}
        reorder={reorder}
        onCreateIn={group.archived || saved ? undefined : onCreateInProject}
        menu={
          group.chatProject && !saved ? (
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
          item.project &&
          group.title &&
          onCreateInProject &&
          !group.archived &&
          !saved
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
      className={
        item.kind === 'row' && item.project
          ? 'conversation-project-rows'
          : undefined
      }
      data-stacked={item.kind === 'row' && item.stacked ? '' : undefined}
      onFocusCapture={() => setFocusedKey(item.key)}
    >
      {item.kind === 'unsent' ? (
        // The last is set off from the chats that were sent.
        <div className={cn(item.last && 'conversation-drafts-end')}>
          <SidebarDraftRow
            draftId={item.key}
            preview={item.draft.preview}
            onlyInTab={item.draft.onlyInTab}
            {...item.look}
            isActive={item.key === activeId}
            touch={touch}
            onNavigate={() => onSelect(item.key)}
            onDiscard={
              onDiscardDraft &&
              ((keyboard) => onDiscardDraft(item.key, keyboard))
            }
            onFileDrop={
              onDropFiles && ((files) => onDropFiles(item.key, files))
            }
          />
        </div>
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

  /* The 8px gutter plus the nav row's own 10px inset puts every glyph, the
 heading and the empty copy on one 18px column. */
  return (
    <div
      className={cn('flex min-h-0 flex-1 flex-col font-inter', NEUTRAL_SURFACE)}
      {...refuseStrayFiles}
    >
      <nav
        aria-label="Chat actions"
        className={cn(
          'flex flex-col gap-1 px-2',
          toggleGutter ? 'pt-3' : 'pt-2.5',
        )}
      >
        {onCreate || onClose ? (
          <div className="flex items-center gap-1">
            {onCreate ? (
              <Pressable
                onClick={onCreate}
                title={hoverTitle('New chat', 'chat.new')}
                className={cn(
                  NAV_ROW,
                  'min-w-0 flex-1',
                  narrow ? 'h-12 text-base' : 'h-8 text-sm',
                  toggleGutter && 'mr-8 w-auto',
                )}
              >
                {/* The chat mark the workspace tabs wear for a chat. */}
                <MessageSquareText className="size-4 shrink-0" aria-hidden />
                <span className="min-w-0 flex-1 truncate">New chat</span>
                {narrow ? null : <ShortcutHint id="chat.new" />}
              </Pressable>
            ) : (
              <span className="flex-1" />
            )}
            {onClose ? (
              <IconButton
                label="Hide chats"
                tooltip={false}
                size="touch"
                onClick={onClose}
                className="shrink-0"
              >
                <Sidebar className="size-5" aria-hidden />
              </IconButton>
            ) : null}
          </div>
        ) : null}
        {onNewProject && projectsMode ? (
          <Pressable
            onClick={onNewProject}
            className={cn(NAV_ROW, narrow ? 'h-12 text-base' : 'h-8 text-sm')}
          >
            <Plus className="size-4 shrink-0" aria-hidden />
            <span className="min-w-0 flex-1 truncate">New project</span>
          </Pressable>
        ) : null}
        {/* New project picks its folder, so with it here Add folder would be a
 second way to the same place; it stays only without projects. */}
        {onAddProject && !(onNewProject && projectsMode) ? (
          <Pressable
            onClick={onAddProject}
            title={hoverTitle('Add folder', 'project.add')}
            className={cn(NAV_ROW, narrow ? 'h-12 text-base' : 'h-8 text-sm')}
          >
            <Plus className="size-4 shrink-0" aria-hidden />
            <span className="min-w-0 flex-1 truncate">Add folder</span>
            {narrow ? null : <ShortcutHint id="project.add" />}
          </Pressable>
        ) : null}
        {/* Search is the console's one search: the ⌘K palette, which lists
 every chat by name beside pages and commands. */}
        <Pressable
          onClick={() => requestPaletteOpen()}
          aria-label="Search and commands"
          title={hoverTitle('Search and commands', 'palette.toggle')}
          className={cn(NAV_ROW, narrow ? 'h-12 text-base' : 'h-8 text-sm')}
        >
          <Search className="size-4 shrink-0" aria-hidden />
          <span className="min-w-0 flex-1 truncate">Search</span>
          {narrow ? null : <ShortcutHint id="palette.toggle" />}
        </Pressable>
      </nav>

      <div className="flex items-center justify-between gap-2 px-2 pt-3 pb-1 pl-4.5">
        <h2 className="shrink-0 font-inter text-base font-medium text-muted-foreground sm:text-sm">
          Chats
        </h2>
        {/* In the heading's row, so no row moves when it goes. Always there, or
 a screen reader doesn't hear it. */}
        <span
          role="status"
          title={
            saved
              ? 'The list from your last visit, until the engine answers'
              : undefined
          }
          className="mr-auto min-w-0 truncate text-xs text-muted-foreground"
        >
          {saved ? savedWords(savedAt) : null}
        </span>
        {/* While it's a copy the view can't be changed: what is chosen may not
 be known yet, and a change would be saved over it. */}
        <div className="flex items-center gap-0.5" inert={saved || undefined}>
          {onImport ? (
            <IconButton
              label="Import chats"
              tooltip={narrow ? false : undefined}
              size={narrow ? 'touch' : 'sm'}
              onClick={onImport}
            >
              <Download className="size-4" aria-hidden />
            </IconButton>
          ) : null}
          <ConversationFilterMenu
            view={effectiveView}
            onViewChange={changeView}
            narrow={narrow}
            defaults={viewDefaults}
            harnesses={harnessesAvailable}
          />
        </div>
      </div>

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
      {/* biome-ignore lint/a11y/noStaticElementInteractions: the drop zone of the rows' own drag, which the menus' Move up / Move down mirror for the keyboard. */}
      <div
        ref={listRef}
        {...pickProps}
        // Taken on the way in too: the rows part under a pointer that rests, and
        // a release right then would be refused.
        onDragEnter={onListDragOver}
        onDragOver={onListDragOver}
        onDrop={onListDrop}
        className="conversation-list-scroll min-h-0 flex-1 overflow-y-auto overscroll-contain px-2 py-1"
      >
        {items.length > 0 ? (
          <div
            className={cn(uiClasses.tree, 'conversation-tree')}
            data-narrow={narrow || undefined}
          >
            <ListedConversations value={conversations}>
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
            </ListedConversations>
          </div>
        ) : null}
        {sections.length === 0 &&
        (started.length > 0 || unsent.length === 0) ? (
          <div className="flex flex-col items-start gap-2 px-2.5 py-6 font-inter text-base text-ink-ghost sm:text-sm">
            {started.length === 0 ? (
              'No chats yet. Start one with New chat.'
            ) : (
              <>
                {/* Every chat is hidden by the kind filter, not missing:
 say so, and put the way back one click away. */}
                No chats match these filters.
                {saved ? null : (
                  <Button
                    variant="quiet"
                    size="sm"
                    className="-ml-2.5"
                    onClick={() => changeView(viewDefaults)}
                  >
                    Clear filters
                  </Button>
                )}
              </>
            )}
          </div>
        ) : null}
        {/* Below the empty state too: the chats a filter keeps may all be
            older than the listed ones. */}
        {onLoadMore ? <LoadMore onLoadMore={onLoadMore} /> : null}
      </div>
      <UndoNotice />
      {/* Claude Code accounts' week (chat-projects §4.3.3): whenever the
          list shows, on an engine with the whole feature. */}
      <UsageFooter notice={notice} />
    </div>
  )
}

/** The end of the list while older chats are left: adds the next page. */
function LoadMore({ onLoadMore }: { onLoadMore: () => Promise<void> }) {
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
