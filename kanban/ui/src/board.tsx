import {
  type Host,
  type LiveAnnouncement,
  LiveRegion,
  PageHeader,
  type PageHeaderMenuItem,
  PageMain,
  type PageRenderProps,
  PageShell,
  ShadcnButton,
  ShadcnTabs,
  ShadcnTabsList,
  ShadcnTabsTrigger,
  useConfirm,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useContainerNarrow, usePaneState } from '@iii-dev/console-ui/hooks'
import { Bookmark, Columns3, Folder, Layers, Plus, RefreshCw, Tag, Trash2, Users, X } from '@iii-workers/icons'
import { type DragEvent, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { BoardColumnView, BoardSkeleton, COLUMNS } from './board/board-column'
import { TicketCard } from './board/ticket-card'
import { useBoardScroll } from './board/use-board-scroll'
import {
  applyRead,
  applyWrite,
  buildSwimlanes,
  coerceGroup,
  dropRefusal,
  flattenLanes,
  fullIndex,
  type GroupBy,
  knownLaneIds,
  laneChange,
  laneIdOf,
  type Swimlane,
  subtaskStats,
  type Tombstones,
  upsertSummary,
  type Write,
  type WriteKind,
} from './board-state'
import { FilterBar, LayoutToggle, SaveViewDialog, ViewTabs } from './filter-bar'
import {
  ALL_VIEW,
  allLabels,
  applyFilters,
  coerceFilters,
  coerceViews,
  EMPTY_FILTERS,
  type Filters,
  isChangedSinceVisit,
  isEmpty,
  type MatchContext,
  MINE_VIEW,
  type SavedView,
  sameFilters,
  validVisit,
} from './filters'
import { coerceView, HubTabs, type HubView, ProjectSwitcher } from './hub'
import { TicketList } from './list'
import { CreateTicketDialog } from './overlays'
import { contextTicket } from './panel-context'
import { resolveEntity } from './plan-rules'
import { ConvertDialog, NewProjectDialog, ProjectsOverview } from './projects'
import {
  type AgentProfile,
  api,
  BOARD_PAGE_ID,
  type BoardColumn,
  type BoardData,
  CONFIG_EVENT,
  noteOwnWrite,
  OWN_WRITES,
  PLAN_CHANGED_EVENT,
  PROJECTS_PAGE_ID,
  RELEASES_PAGE_ID,
  statusLabel,
  subscribeChanges,
  summarizeTicket,
  TICKET_PAGE_ID,
  type Ticket,
  type TicketSummary,
  useOwnWritesVersion,
} from './shared'
import { cellKey, DragLine, type DropTarget, SwimlaneGrid, SwimlaneSections } from './swimlanes'
import { BoardSwitcher, TeamBoardBar, useBoards, withBoards } from './team/boards'
import { InboxBell } from './team/inbox'
import { TicketDialog } from './ticket-dialog'
import { TreeView } from './tree/tree-view'
import { Empty, Notice } from './ui/feedback'
import { IconAction } from './ui/icon-action'

/* The second header: search and Filter on the left, Display and Board/List on the right. Tailwind (`tw:`). */
const SUBBAR =
  'tw:flex tw:min-h-11 tw:shrink-0 tw:items-center tw:gap-1.5 tw:bg-neutral-50 tw:px-6 tw:py-1.5 tw:dark:bg-black'

type DragState = { id: string; from: string; height: number }

/** What the New ticket dialog opens with: a status, and the swimlane it was started from (its release, project or parent, and its name). */
type NewTicket = {
  status: string
  project?: string | null
  release?: string | null
  parent?: string | null
  lane?: string
}

/** A new ticket starts in the swimlane it was asked from. A subtask begins with its parent's project and release. */
function newIn(lane: Swimlane, status: string): NewTicket {
  if (lane.facet === 'release') return { status, release: lane.value, lane: lane.short }
  if (lane.facet === 'project') return { status, project: lane.value, lane: lane.short }
  const parent = lane.parent
  return {
    status,
    parent: lane.value,
    lane: lane.short,
    ...(parent ? { project: parent.project_id, release: parent.release_id } : {}),
  }
}

/** The writes of one card go one after the other, whichever pane made them: a second drop must not overtake the first. */
const moveTails = new Map<string, Promise<void>>()

/** A callback that keeps its identity and runs the latest closure: the memoised swimlane cells are not redrawn by it. */
function useLatest<A extends unknown[], R>(fn: (...args: A) => R): (...args: A) => R {
  const latest = useRef(fn)
  useLayoutEffect(() => {
    latest.current = fn
  })
  return useCallback((...args: A) => latest.current(...args), [])
}

/** Panel contexts that asked to open a ticket and were handled, so a remount does not open it again. */
const handledTicketContexts = new Set<number>()

/** Panel contexts (`panelContext.id`) a board already applied: the host keeps the last one per page for good. */
const handledContexts = new Set<number>()

/** Set by dragstart: only a drag that carries it is a ticket drag (not a file, a selection, another pane's card). */
const DRAG_TYPE = 'application/x-kanban-ticket'
const carriesTicket = (event: DragEvent) => Array.from(event.dataTransfer?.types ?? []).includes(DRAG_TYPE)

const VIEWS_KEY = 'kanban:views'
/** Dispatched on window after the views are written, so the other panes of this document pick them up. */
const VIEWS_EVENT = 'kanban:views-changed'

/** Saved views are shared by every pane and tab, so the next list is built from storage, not from this pane's copy. */
function readViews(): SavedView[] | null {
  try {
    const raw = localStorage.getItem(VIEWS_KEY)
    return coerceViews(raw === null ? [] : JSON.parse(raw))
  } catch {
    return null
  }
}

/**
 * The Kanban hub: one page for a project and its work. The header picks the project (or every project) and the
 * view — Overview, Board or Tree — and both stay with the pane. A card opens its ticket in a dialog over the
 * board, so closing it lands where you were. The Projects page is the same hub, opened on the Overview.
 */
export const BoardPage = withBoards(function BoardPage({
  host,
  onRequestClose,
  paneId,
  tabId,
  commands,
  panelContext,
  entry = 'board',
}: PageRenderProps & { host: Host; entry?: 'board' | 'projects' }) {
  const boards = useBoards()
  const [data, setData] = useState<BoardData | null>(null)
  // The latest board, readable between renders: every write is applied to it, not to a stale closure.
  const dataRef = useRef<BoardData | null>(null)
  const tombstones = useRef<Tombstones>(new Map())
  const [agents, setAgents] = useState<AgentProfile[]>([])
  const [loading, setLoading] = useState(true)
  const [loadError, setLoadError] = useState<string | null>(null)
  // The banner above the board: nothing saved by default; a move can be saved in part.
  const [notice, setNotice] = useState<{ headline: string; detail: string } | null>(null)
  const setActionError = useCallback(
    (detail: string | null) => setNotice(detail === null ? null : { headline: 'That change was not saved', detail }),
    [],
  )
  const [creating, setCreating] = useState<NewTicket | null>(null)
  const [savingView, setSavingView] = useState(false)
  const { confirm, dialog: confirmDialog } = useConfirm()
  // The ticket in the dialog over the board (a key or id); null = none.
  const [dialogTicket, setDialogTicket] = useState<string | null>(boards?.opening.current?.ticket ?? null)
  const [creatingProject, setCreatingProject] = useState(false)
  const [converting, setConverting] = useState(false)
  const [announcement, setAnnouncement] = useState<LiveAnnouncement | null>(null)
  const announceSeq = useRef(0)
  const announce = useCallback(
    (text: string) => setAnnouncement({ seq: ++announceSeq.current, text, urgency: 'polite' }),
    [],
  )
  const [drag, setDrag] = useState<DragState | null>(null)
  const [dropTarget, setDropTarget] = useState<DropTarget | null>(null)
  const { ref: narrowRef, narrow } = useContainerNarrow({ below: 760 })
  const paneKey = paneId || tabId || 'default'
  const [activeLane, setActiveLane] = usePaneState<string>(`kanban:lane:${paneKey}`, 'backlog')
  const dragRef = useRef<DragState | null>(null)
  // Wheel, pan and edge auto-scroll on the wide board (see use-board-scroll).
  const { ref: boardScrollRef, edges: scrollEdges } = useBoardScroll(drag !== null)
  const dragSeq = useRef(0)
  // The project the hub is on (id; a name from a link resolves) and the view; both per pane.
  const [storedScope, setScope] = usePaneState<string | null>(`kanban:scope:${paneKey}`, null)
  const [storedView, setView] = usePaneState<HubView>(
    `kanban:hub-view:${paneKey}`,
    entry === 'projects' ? 'overview' : 'board',
  )
  const view = coerceView(storedView, entry === 'projects' ? 'overview' : 'board')

  const [storedViews, setStoredViews] = usePaneState<SavedView[]>(VIEWS_KEY, [])
  const [activeViewId, setActiveViewId] = usePaneState<string>(`kanban:view:${paneKey}`, ALL_VIEW.id)
  const [storedFilters, setFilters] = usePaneState<Filters>(`kanban:filters:${paneKey}`, EMPTY_FILTERS)
  const [storedLayout, setLayout] = usePaneState<'board' | 'list'>(`kanban:layout:${paneKey}`, 'board')
  const [storedGroup, setGroup] = usePaneState<GroupBy>(`kanban:group:${paneKey}`, 'none')
  const [showEmpty, setShowEmpty] = usePaneState<boolean>(`kanban:swim-empty:${paneKey}`, false)
  // Swimlanes the user folded or unfolded; the rest follow their default.
  const [folded, setFolded] = usePaneState<Record<string, boolean>>(`kanban:swim-fold:${paneKey}`, {})
  // Swimlane cells opened up in place ("Show N more"); a visit to the board starts them closed again.
  const [openCells, setOpenCells] = useState<ReadonlySet<string>>(new Set())
  const [lastVisit, setLastVisit] = useState<string | null>(null)
  const visitRead = useRef(false)
  // Writes this tab made (any pane): they are not "changed since your last visit", later edits by others are.
  const ownVersion = useOwnWritesVersion()

  const canOpenPane = Boolean(host.panels && typeof host.panels.open === 'function')

  // Reached from the other board for a ticket (opened above) or a project: once.
  const opening = boards?.opening
  useEffect(() => {
    const project = opening?.current?.project
    if (opening) opening.current = null
    if (!project) return
    setScope(project)
    setView('overview')
  }, [opening, setScope, setView])

  // The previous visit is read once per pane, when the board arrives; the new one is written when the
  // pane goes away, so every pane opened in a session compares against the same previous visit.
  const visitKey = data ? `kanban:last-visit:${data.id_prefix}` : null
  useEffect(() => {
    if (!visitKey) return
    if (!visitRead.current) {
      visitRead.current = true
      try {
        setLastVisit(validVisit(localStorage.getItem(visitKey)))
      } catch {
        undefined
      }
    }
    const stamp = () => {
      try {
        localStorage.setItem(visitKey, new Date().toISOString())
      } catch {
        undefined
      }
    }
    window.addEventListener('pagehide', stamp)
    return () => {
      window.removeEventListener('pagehide', stamp)
      stamp()
    }
  }, [visitKey])

  const userViews = useMemo(() => coerceViews(storedViews), [storedViews])
  // Among others, "what is mine" is a question; on a board of one's own it is every ticket.
  const shared = agents.some((agent) => agent.person)
  const views = useMemo(() => [ALL_VIEW, ...(shared ? [MINE_VIEW] : []), ...userViews], [shared, userViews])
  const activeView = views.find((view) => view.id === activeViewId) ?? ALL_VIEW
  const filters = useMemo(() => coerceFilters(storedFilters), [storedFilters])
  const layout = storedLayout === 'list' ? 'list' : 'board'
  const group: GroupBy = layout === 'board' ? coerceGroup(storedGroup) : 'none'
  const columns = data?.columns ?? []
  const projects = data?.projects ?? []
  const releases = data?.releases ?? []
  const doneStatus = data?.done_status || columns[columns.length - 1]?.id || ''
  const canceledStatus = data?.canceled_status ?? null
  const visibleLane = columns.find((column) => column.id === activeLane) ?? columns[0] ?? null
  // A narrow pane shows one lane, so New ticket starts in that lane (the lane header with its own add is gone).
  const laneNew = narrow && layout === 'board' ? visibleLane : null
  const newStatus = laneNew?.id ?? data?.default_status ?? 'backlog'
  const newLabel = laneNew ? `New ticket in ${laneNew.label}` : 'New ticket'
  const allTickets = useMemo(() => (data?.columns ?? []).flatMap((column) => column.tickets), [data])
  const scope = useMemo(() => resolveEntity(projects, storedScope) ?? null, [projects, storedScope])
  // A project that is gone (deleted, or this board has another prefix) falls back to every project once the board
  // has been read; before that, the stored id is kept.
  const scopeId = scope?.id ?? null
  const inScope = useCallback((ticket: TicketSummary) => !scopeId || ticket.project_id === scopeId, [scopeId])
  // The tickets of the project on screen: what the board, its filters and its counts work on.
  const tickets = useMemo(() => (scopeId ? allTickets.filter(inScope) : allTickets), [allTickets, inScope, scopeId])
  // The columns with only those tickets: lanes, swimlanes and their counts. Writes still place a card among the
  // whole column (`fullIndex` reads `columns`).
  const shownColumns = useMemo(
    () => (scopeId ? columns.map((column) => ({ ...column, tickets: column.tickets.filter(inScope) })) : columns),
    [columns, inScope, scopeId],
  )
  // `now` is re-read whenever the board data changes.
  const ctx = useMemo<MatchContext>(
    () => ({ lastVisit, now: Date.now(), own: OWN_WRITES }),
    [lastVisit, data, ownVersion],
  )
  const shown = useMemo(() => applyFilters(tickets, filters, ctx), [tickets, filters, ctx])
  const shownIds = useMemo(() => new Set(shown.map((ticket) => ticket.id)), [shown])
  /**
   * The dialog's previous / next: the tickets on screen, column by column, top to bottom (as the board draws them).
   * A narrow board draws one lane, so J / K stay in it.
   */
  const dialogOrder = useMemo(
    () =>
      (narrow && layout === 'board' ? (visibleLane ? [visibleLane] : []) : columns).flatMap((column) =>
        column.tickets
          .filter((ticket) => shownIds.has(ticket.id))
          .map((ticket) => ({ id: ticket.id, key: ticket.key })),
      ),
    [columns, layout, narrow, visibleLane, shownIds],
  )
  const filtering = !isEmpty(filters)
  // Subtasks and their parents are read off the whole board, not the filtered one: "2/12" does not change with a search.
  const subtasks = useMemo(
    () => subtaskStats(allTickets, doneStatus, canceledStatus),
    [allTickets, doneStatus, canceledStatus],
  )
  const keyById = useMemo(() => new Map(allTickets.map((ticket) => [ticket.id, ticket.key])), [allTickets])
  const titleById = useMemo(() => new Map(allTickets.map((ticket) => [ticket.id, ticket.title])), [allTickets])
  const lanes = useMemo(
    () =>
      group === 'none'
        ? []
        : buildSwimlanes({
            by: group,
            columns: shownColumns,
            shownIds,
            releases,
            projects,
            doneStatus,
            canceledStatus,
            showEmpty,
          }),
    [group, shownColumns, shownIds, releases, projects, doneStatus, canceledStatus, showEmpty],
  )
  const laneById = useMemo(() => new Map(flattenLanes(lanes).map((lane) => [lane.id, lane])), [lanes])
  // The ids the swimlanes stand for: a ticket that names any other sits in the "No …" lane, whatever it names.
  const known = useMemo(
    () => (group === 'none' ? new Set<string>() : knownLaneIds(group, tickets, releases, projects)),
    [group, tickets, releases, projects],
  )
  /** Why a card cannot be dropped in a swimlane (null = it can): the lane header and the drop both ask this. */
  const refuseDrop = useCallback(
    (ticket: TicketSummary, lane: Swimlane) =>
      group === 'none' ? null : dropRefusal(lane, ticket, laneIdOf(ticket, group, known), subtasks.has(ticket.id)),
    [group, known, subtasks],
  )
  const isFolded = useCallback(
    (lane: Swimlane) =>
      (folded && typeof folded === 'object' ? folded[lane.id] : undefined) ??
      (lane.state === 'planned' || lane.kind === 'group'),
    [folded],
  )
  const toggleLane = useCallback(
    (lane: Swimlane) => setFolded({ ...folded, [lane.id]: !isFolded(lane) }),
    [folded, isFolded, setFolded],
  )
  const edited = !sameFilters(filters, activeView.filters)
  const viewCounts = useMemo(
    () => Object.fromEntries(views.map((view) => [view.id, applyFilters(tickets, view.filters, ctx).length])),
    [views, tickets, ctx],
  )

  const selectView = (view: SavedView) => {
    setActiveViewId(view.id)
    setFilters(view.filters)
  }

  /** Write the list now (the other panes read it back from storage), then tell them. */
  const writeViews = (next: SavedView[]) => {
    try {
      localStorage.setItem(VIEWS_KEY, JSON.stringify(next))
    } catch {
      undefined
    }
    setStoredViews(next)
    window.dispatchEvent(new CustomEvent(VIEWS_EVENT))
  }

  const saveView = (name: string) => {
    const view: SavedView = { id: `v${Date.now().toString(36)}`, name, filters }
    writeViews([...(readViews() ?? userViews), view])
    setActiveViewId(view.id)
  }

  const deleteView = (id: string) => {
    writeViews((readViews() ?? userViews).filter((view) => view.id !== id))
    if (activeView.id === id) selectView(ALL_VIEW)
  }

  // Views saved or deleted by another pane of this document (event) or by another tab (storage).
  useEffect(() => {
    const sync = () => {
      const next = readViews()
      if (next) setStoredViews(next)
    }
    const onStorage = (event: StorageEvent) => {
      if (event.key === VIEWS_KEY || event.key === null) sync()
    }
    window.addEventListener(VIEWS_EVENT, sync)
    window.addEventListener('storage', onStorage)
    return () => {
      window.removeEventListener(VIEWS_EVENT, sync)
      window.removeEventListener('storage', onStorage)
    }
  }, [setStoredViews])

  const publish = useCallback((next: BoardData) => {
    dataRef.current = next
    setData(next)
  }, [])

  // While a board read or a move is in flight, the tickets that arrive are also kept here, in order, so a
  // read that started before them can have them replayed over it. Cleared when nothing is in flight.
  const journal = useRef<Write[]>([])
  const pending = useRef(0)
  const begin = useCallback(() => {
    pending.current += 1
    return journal.current.length
  }, [])
  const end = useCallback(() => {
    pending.current -= 1
    if (pending.current === 0) journal.current = []
  }, [])

  // A card dropped into another swimlane is written in two calls (its release, project or parent, then its place).
  // Until the second lands, what the first one reports still carries the old status: keep the card where it was dropped.
  const held = useRef(new Map<string, { status: string; order: number }>())

  /** A ticket as the worker has it (event, reply, bulk result): applied unless the board is already past it. */
  const write = useCallback(
    (reported: TicketSummary, kind: WriteKind = {}) => {
      const hold = held.current.get(reported.id)
      const summary = hold && !kind.moved ? { ...reported, ...hold } : reported
      if (pending.current > 0) journal.current.push({ summary, kind })
      const current = dataRef.current
      if (!current) return
      const next = applyWrite(current, summary, tombstones.current, kind)
      if (next !== current) publish(next)
    },
    [publish],
  )

  const loadSeq = useRef(0)
  /** Read the board. Only the newest read is applied; `quiet` reads show no spinner or error. */
  const load = useCallback(
    async (quiet = false): Promise<'applied' | 'superseded' | 'failed'> => {
      const token = ++loadSeq.current
      const from = begin()
      if (!quiet) {
        setLoading(true)
        setLoadError(null)
      }
      try {
        const board = await api.board(host.iii)
        if (token !== loadSeq.current) return 'superseded'
        publish(applyRead(board, journal.current.slice(from), tombstones.current))
        setLoadError(null)
        return 'applied'
      } catch (error) {
        if (token !== loadSeq.current) return 'superseded'
        if (!quiet) setLoadError(errorMessage(error))
        return 'failed'
      } finally {
        end()
        if (token === loadSeq.current) setLoading(false)
      }
    },
    [host, begin, end, publish],
  )

  useEffect(() => {
    void load()
  }, [load])

  // Project and release edits fire no ticket event: read the board again when the pane comes back into view,
  // and when a Releases or Projects page of this tab announces a write.
  useEffect(() => {
    const onVisible = () => {
      if (document.visibilityState === 'visible') void load(true)
    }
    const onPlan = () => void load(true)
    document.addEventListener('visibilitychange', onVisible)
    window.addEventListener(PLAN_CHANGED_EVENT, onPlan)
    return () => {
      document.removeEventListener('visibilitychange', onVisible)
      window.removeEventListener(PLAN_CHANGED_EVENT, onPlan)
    }
  }, [load])

  // Other screens open the hub with a context. The Releases page and older links: `{ group, release | project,
  // layout }` (`project: ''` is "No project", a filter). The Projects page, palette and chat: `{ id }` (a project
  // to show) and `{ action: 'new' | 'convert' }`. The host hands the last context to every mount: act once.
  useEffect(() => {
    const context = panelContext?.context as
      | { group?: unknown; release?: unknown; project?: unknown; layout?: unknown; id?: unknown; action?: unknown }
      | undefined
    if (!context || typeof context !== 'object') return
    if (panelContext && handledContexts.has(panelContext.id)) return
    if (panelContext) handledContexts.add(panelContext.id)
    if (typeof context.id === 'string' && context.id) {
      setScope(context.id)
      setView('overview')
    }
    if (context.action === 'new') setCreatingProject(true)
    if (context.action === 'convert') setConverting(true)
    const release = typeof context.release === 'string' ? context.release : null
    const project = typeof context.project === 'string' ? context.project : null
    if (context.layout === 'list' || context.group || release !== null || project !== null) setView('board')
    if (context.layout === 'list') setLayout('list')
    // A project is the hub's scope, not a filter; grouping by project inside one would be a single lane.
    if (project) setScope(project)
    const groupBy = project && context.group === 'project' ? null : context.group
    if (groupBy === 'release' || groupBy === 'project' || groupBy === 'parent') {
      setLayout('board')
      setGroup(groupBy)
    }
    if (release) {
      // The lane (planned ones are folded by default) and the group a released release sits under: nothing to
      // see otherwise. The group only exists under the filter below when the release is released.
      setFolded((prev) => ({
        ...(prev && typeof prev === 'object' ? prev : {}),
        'release:released': false,
        [`release:${release}`]: false,
      }))
    }
    if (release !== null || project === '') {
      // A release spans projects: a link that names no project shows all of it, not the part in this pane's project.
      if (!project) setScope(null)
      setActiveViewId(ALL_VIEW.id)
      setFilters({
        ...EMPTY_FILTERS,
        releases: release !== null ? [release] : [],
        projects: project === '' ? [''] : [],
      })
    }
  }, [panelContext, setActiveViewId, setFilters, setFolded, setGroup, setLayout, setScope, setView])

  // What is on screen is remembered by id: a project reached by name survives a rename.
  // Only while the stored value is still the one resolved: a link applied in the same commit wins.
  useEffect(() => {
    if (scope && scope.id !== storedScope) setScope((current) => (current === storedScope ? scope.id : current))
  }, [scope, storedScope, setScope])

  const agentsSeq = useRef(0)
  const loadAgents = useCallback(() => {
    const token = ++agentsSeq.current
    void api
      .agents(host.iii)
      .then((result) => {
        if (token === agentsSeq.current) setAgents(result.agents ?? [])
      })
      .catch(() => undefined)
  }, [host])
  useEffect(() => {
    loadAgents()
    return () => {
      agentsSeq.current += 1
    }
  }, [loadAgents])

  // A ticket that names a project or release this board has not heard of (created a moment ago, elsewhere):
  // read the board once more, after the burst of events that usually comes with it.
  const refetch = useRef<number | undefined>(undefined)
  useEffect(() => () => window.clearTimeout(refetch.current), [])

  useEffect(() => {
    return subscribeChanges(host.iii, (event) => {
      // Columns or statuses changed outside this pane: the board read carries them. So do people coming and going.
      if (event?.event === CONFIG_EVENT) {
        void load(true)
        loadAgents()
        return
      }
      if (!event?.ticket) return
      write(summarizeTicket(event.ticket), {
        moved: event.event === 'ticket.moved',
        restored: event.event === 'ticket.restored',
      })
      const board = dataRef.current
      const { project_id: project, release_id: release } = event.ticket
      if (
        board &&
        ((project && !board.projects.some((p) => p.id === project)) ||
          (release && !board.releases.some((r) => r.id === release)))
      ) {
        window.clearTimeout(refetch.current)
        refetch.current = window.setTimeout(() => void load(true), 400)
      }
    })
  }, [host, write, load, loadAgents])

  useEffect(
    () =>
      commands?.register([
        {
          id: 'new-ticket',
          title: 'New ticket',
          enabled: () => dialogTicket === null,
          run: () => setCreating({ status: newStatus }),
        },
        { id: 'refresh', title: 'Refresh board', run: () => void load() },
        {
          id: 'clear-filters',
          title: 'Clear filters',
          enabled: () => !isEmpty(filters),
          run: () => setFilters(EMPTY_FILTERS),
        },
      ]),
    [commands, newStatus, filters, dialogTicket, load, setFilters],
  )

  const clearDrag = useCallback(() => {
    dragSeq.current += 1
    dragRef.current = null
    setDrag(null)
    setDropTarget(null)
  }, [])

  // The ticket being dragged was deleted meanwhile: there is nothing left to drop.
  useEffect(() => {
    if (drag && !tickets.some((ticket) => ticket.id === drag.id)) clearDrag()
  }, [drag, tickets, clearDrag])

  /** A ticket over the board: the dialog. The board underneath is never unmounted, so its scroll stays put. */
  const openDialog = useCallback((key: string) => setDialogTicket(key), [])

  /** A ticket in a pane of its own (the card's corner action); the dialog when the console has no panes. */
  const openTicket = useCallback(
    (id: string) => {
      if (canOpenPane) host.panels?.open({ pageId: TICKET_PAGE_ID, context: { id } })
      else openDialog(id)
    },
    [canOpenPane, host, openDialog],
  )

  // The local control plane opens a ticket with `{ ticket: <id> }` (a row of the company view): once per context.
  useEffect(() => {
    if (!panelContext || handledTicketContexts.has(panelContext.id)) return
    const ticket = contextTicket(panelContext.context)
    if (!ticket) return
    handledTicketContexts.add(panelContext.id)
    openTicket(ticket)
  }, [panelContext, openTicket])

  /**
   * Put a card in a status at a position; `facet` also moves it to another release, project or parent (`value`
   * null = none, `name` the swimlane): that is its own write, then the move, so the history says what happened.
   */
  const applyMove = useCallback(
    (
      id: string,
      status: string,
      index: number,
      facet?: { key: 'release' | 'project' | 'parent'; value: string | null; name: string },
    ) => {
      const before = dataRef.current
      const moving = before?.columns.flatMap((column) => column.tickets).find((ticket) => ticket.id === id)
      if (!before || !moving) return
      // Optimistic: the worker renumbers the target lane (and compacts the one the card left); so do we.
      const placed = { ...moving, status, order: index + 1, ...(facet ? { [`${facet.key}_id`]: facet.value } : {}) }
      publish({ ...before, columns: upsertSummary(before.columns, placed, true) })
      const from = begin()
      // A hold left by an earlier drop of this card (still being written) stays up until this one is done as well.
      const hold = { status, order: index + 1 }
      if (facet || held.current.has(id)) held.current.set(id, hold)
      // The card as the worker has it once its swimlane is saved: if the move then fails, that is what stays.
      let relocated: Ticket | null = null
      const move = () => api.move(host.iii, { id, status, index, actor: 'user' })
      const save = () =>
        Promise.resolve()
          .then(() =>
            facet
              ? api.update(host.iii, { id, [facet.key]: facet.value, actor: 'user' }).then((updated) => {
                  relocated = updated
                  noteOwnWrite(updated)
                  return move()
                })
              : move(),
          )
          .then((ticket) => {
            setActionError(null)
            noteOwnWrite(ticket)
            write(summarizeTicket(ticket), { moved: true })
            // Another ticket changed while this move was pending (its place was drawn against our guess), or the
            // worker found nothing to change: read the board once more. Otherwise the drawn lane is the real one.
            const crowded = journal.current.slice(from).some((entry) => entry.summary.id !== id)
            if (crowded || Date.parse(ticket.updated_at) <= Date.parse(moving.updated_at)) void load(true)
          })
          .catch((error) => {
            const saved = relocated
            if (saved && facet) {
              setNotice({
                headline: 'That change was saved in part',
                detail: `Moved to ${facet.name}, but the status change failed: ${errorMessage(error)}`,
              })
            } else {
              setActionError(errorMessage(error))
            }
            // If the board cannot be read either, show it as it was before the move rather than a move that never
            // happened (keeping the swimlane the worker did save).
            void load().then((result) => {
              if (result === 'failed') {
                publish(saved ? { ...before, columns: upsertSummary(before.columns, summarizeTicket(saved)) } : before)
              }
            })
          })
          .finally(() => {
            if (held.current.get(id) === hold) held.current.delete(id)
            end()
          })
      // After the writes of the card's earlier drops, so the last drop is the last write. `save` never rejects.
      const job = (moveTails.get(id) ?? Promise.resolve()).then(save)
      moveTails.set(id, job)
      void job.then(() => {
        if (moveTails.get(id) === job) moveTails.delete(id)
      })
    },
    [host, load, publish, begin, end, write, setActionError],
  )

  const handleDragStart = useCallback(
    (ticket: TicketSummary, event: DragEvent<HTMLElement>) => {
      const source = event.currentTarget
      event.dataTransfer.effectAllowed = 'move'
      event.dataTransfer.setData(DRAG_TYPE, ticket.id)
      event.dataTransfer.setData('text/plain', ticket.id)
      const height = source.getBoundingClientRect().height
      const token = ++dragSeq.current
      // The browser sends dragend to the node the drag started on, even when React has replaced it since (the
      // card was moved to another lane by someone else): listen there, not through React or window.
      source.addEventListener(
        'dragend',
        () => {
          if (dragSeq.current === token) clearDrag()
        },
        { once: true },
      )
      window.setTimeout(() => {
        if (dragSeq.current !== token) return
        const state = { id: ticket.id, from: ticket.status, height }
        dragRef.current = state
        setDrag(state)
      }, 0)
    },
    [clearDrag],
  )

  /** `lane` is the swimlane the cell belongs to, null on a board without swimlanes (one cell per status). */
  const handleDragOver = useCallback((lane: string | null, status: string, event: DragEvent<HTMLElement>) => {
    const dragged = dragRef.current
    if (!dragged || !carriesTicket(event)) return
    event.preventDefault()
    event.dataTransfer.dropEffect = 'move'
    const cards = Array.from(event.currentTarget.querySelectorAll<HTMLElement>('[data-ticket-card]'))
    const others = cards.filter((node) => node.dataset.ticketId !== dragged.id)
    const at = cards.findIndex((node) => node.dataset.ticketId === dragged.id)
    const ids = others.map((node) => node.dataset.ticketId ?? '')
    let index = others.length
    for (let i = 0; i < others.length; i += 1) {
      const rect = others[i].getBoundingClientRect()
      if (event.clientY < rect.top + rect.height / 2) {
        index = i
        break
      }
    }
    setDropTarget((current) =>
      current &&
      current.lane === lane &&
      current.status === status &&
      current.index === index &&
      current.at === at &&
      current.ids.join() === ids.join()
        ? current
        : { lane, status, index, ids, at },
    )
  }, [])

  const handleDragLeave = useCallback((event: DragEvent<HTMLElement>) => {
    const next = event.relatedTarget as Node | null
    if (next && event.currentTarget.contains(next)) return
    setDropTarget(null)
  }, [])

  const handleDrop = useLatest((lane: string | null, status: string, event: DragEvent<HTMLElement>) => {
    const dragged = dragRef.current
    if (!dragged || !carriesTicket(event)) return
    event.preventDefault()
    const target = dropTarget
    clearDrag()
    if (!target || target.status !== status || target.lane !== lane) return
    const ticket = tickets.find((t) => t.id === dragged.id)
    if (!ticket) return
    const swim = lane === null ? undefined : laneById.get(lane)
    if (swim && refuseDrop(ticket, swim)) return
    // Dropped between the same visible neighbours it already has: nothing to write.
    if (target.at === target.index) return
    // The drop index counts the cards drawn in the cell; the server wants it among the whole column.
    const index = fullIndex(
      columns.find((column) => column.id === status)?.tickets ?? [],
      target.ids,
      target.index,
      ticket.id,
    )
    // Another swimlane: also set its release, project or parent ("No release" clears it).
    const facet = swim ? laneChange(ticket, swim, known) : undefined
    // The card may land past "Show N more": open the cell it was dropped in.
    if (lane !== null) setOpenCells((cells) => new Set(cells).add(cellKey(lane, status)))
    applyMove(ticket.id, status, index, facet)
  })

  const priorities = useMemo(() => data?.priorities ?? [], [data?.priorities])
  const dragged = useMemo(() => (drag ? tickets.find((ticket) => ticket.id === drag.id) : undefined), [drag, tickets])
  const visibleCards = (column: BoardColumn) => column.tickets.filter((ticket) => shownIds.has(ticket.id))
  /** A column as this project has it (every ticket when the hub shows every project). */
  const shownColumn = (column: BoardColumn) => shownColumns.find((candidate) => candidate.id === column.id) ?? column
  const laneCount = (column: BoardColumn) => {
    const total = shownColumn(column).tickets.length
    return filtering ? `${visibleCards(column).length} of ${total}` : String(total)
  }

  // Everything below up to the swimlane props keeps its identity while a card is dragged over the board, so the
  // memoised cards, cells and swimlanes are only redrawn where the drop target moves.
  const renderCard = useCallback(
    (ticket: TicketSummary, dragging: boolean) => (
      <TicketCard
        agents={agents}
        canOpenPane={canOpenPane}
        changed={isChangedSinceVisit(ticket, ctx)}
        doneStatus={doneStatus}
        dragging={dragging}
        highlight={filters.labels}
        now={ctx.now}
        onDragStart={handleDragStart}
        canceledStatus={canceledStatus}
        columns={columns}
        onOpen={openDialog}
        onOpenPane={openTicket}
        onStatus={changeStatus}
        // A parent the board does not hold (deleted) is not named: its key would lead nowhere.
        parentKey={ticket.parent_id ? keyById.get(ticket.parent_id) : undefined}
        parentTitle={ticket.parent_id ? titleById.get(ticket.parent_id) : undefined}
        priorities={priorities}
        subs={subtasks.get(ticket.id)}
        ticket={ticket}
      />
    ),
    [
      agents,
      canOpenPane,
      ctx,
      doneStatus,
      filters.labels,
      handleDragStart,
      keyById,
      titleById,
      openDialog,
      openTicket,
      priorities,
      subtasks,
    ],
  )

  const refuseFor = useCallback((lane: Swimlane) => (dragged ? refuseDrop(dragged, lane) : null), [dragged, refuseDrop])
  const openLane = useCallback(
    (lane: Swimlane) => {
      if (lane.facet === 'parent') openDialog(lane.parent?.key ?? '')
      else if (lane.facet === 'project') {
        // A project lane opens that project's Overview right here.
        if (!lane.value) return
        setScope(lane.value)
        setView('overview')
      } else host.panels?.open({ pageId: RELEASES_PAGE_ID, context: { id: lane.value } })
    },
    [host, openDialog, setScope, setView],
  )
  const onExpand = useCallback((cell: string) => setOpenCells((cells) => new Set(cells).add(cell)), [])
  const onAdd = useCallback((lane: Swimlane, column: BoardColumn) => setCreating(newIn(lane, column.id)), [])
  const onSwimDragOver = useCallback(
    (lane: Swimlane, status: string, event: DragEvent<HTMLElement>) => handleDragOver(lane.id, status, event),
    [handleDragOver],
  )
  const onSwimDrop = useCallback(
    (lane: Swimlane, status: string, event: DragEvent<HTMLElement>) => handleDrop(lane.id, status, event),
    [handleDrop],
  )
  /** The card's status picker: the ticket goes to the end of that lane. */
  const changeStatus = useCallback(
    (ticket: TicketSummary, status: string) => {
      if (status === ticket.status) return
      const lane = dataRef.current?.columns.find((column) => column.id === status)
      applyMove(ticket.id, status, lane?.tickets.length ?? 0)
    },
    [applyMove],
  )

  const swimStatusLabel = useCallback((status: string) => statusLabel(columns, status), [columns])

  const hovered = dropTarget?.lane ? laneById.get(dropTarget.lane) : undefined
  const dragMessage = !dragged
    ? ''
    : hovered && dropTarget
      ? `Drop to move ${dragged.key} to ${statusLabel(columns, dropTarget.status)} in ${hovered.short}`
      : `Moving ${dragged.key}: drop it on a status in a swimlane`

  const swimProps = {
    lanes,
    columns,
    collapsed: isFolded,
    onToggle: toggleLane,
    expanded: openCells,
    onExpand,
    drag,
    dropTarget,
    refuseFor,
    renderCard,
    onDragOver: onSwimDragOver,
    onDragLeave: handleDragLeave,
    onDrop: onSwimDrop,
    onAdd,
    onOpenLane: canOpenPane || group === 'project' || group === 'parent' ? openLane : undefined,
    statusLabel: swimStatusLabel,
    now: ctx.now,
    empty: filtering ? 'No ticket here matches the filters.' : 'No tickets to group yet.',
  }

  const renderLane = (full: BoardColumn, head: boolean) => {
    const column = shownColumn(full)
    return (
      <BoardColumnView
        canceledStatus={canceledStatus}
        cards={visibleCards(column)}
        column={column}
        columns={columns}
        count={laneCount(column)}
        doneStatus={doneStatus}
        drag={drag}
        dropTarget={dropTarget}
        filtering={filtering}
        head={head}
        key={column.id}
        onAdd={() => setCreating({ status: column.id })}
        onDragLeave={handleDragLeave}
        onDragOver={(event) => handleDragOver(null, column.id, event)}
        onDrop={(event) => handleDrop(null, column.id, event)}
        renderCard={renderCard}
      />
    )
  }

  // Search, Filter, Display and the layout switch: in the header when wide, on a row of their own when narrow.
  const controls = (
    <>
      <FilterBar
        agents={agents}
        canSaveView={edited && filtering}
        ctx={ctx}
        filters={filters}
        narrow={narrow}
        onChange={setFilters}
        onSaveView={saveView}
        priorities={priorities}
        projects={projects}
        releases={releases}
        shownCount={shown.length}
        tickets={tickets}
        group={
          layout === 'board'
            ? { value: group, onChange: setGroup, showEmpty, onShowEmptyChange: setShowEmpty }
            : undefined
        }
        end={<LayoutToggle layout={layout} onChange={setLayout} />}
      />
    </>
  )

  // The header's ⋯ menu: what isn't used every minute. The pane's Settings joins it.
  const removeView = async (view: SavedView) => {
    const ok = await confirm({
      title: 'Delete this view?',
      description: "Saved in this browser only; this can't be undone.",
      confirmLabel: 'Delete view',
      tone: 'danger',
    })
    if (ok) deleteView(view.id)
  }
  const teamMenu: PageHeaderMenuItem[] = boards
    ? [{ id: 'team', label: 'Team…', icon: <Users size={16} />, onSelect: boards.manage }]
    : []
  const headerMenu: PageHeaderMenuItem[] = [
    { id: 'refresh', label: 'Refresh board', icon: <RefreshCw size={16} />, onSelect: () => void load() },
    ...teamMenu,
    ...(views.length < 2 ? [] : views).map((view) => ({
      id: `view:${view.id}`,
      label: view.name,
      checked: view.id === activeView.id,
      icon: <Layers size={16} />,
      onSelect: () => selectView(view),
    })),
    ...(edited && filtering
      ? [
          {
            id: 'save-view',
            label: 'Save filters as a view',
            icon: <Bookmark size={16} />,
            onSelect: () => setSavingView(true),
          },
        ]
      : []),
    ...(filtering
      ? [{ id: 'clear', label: 'Clear filters', icon: <X size={16} />, onSelect: () => setFilters(EMPTY_FILTERS) }]
      : []),
    ...(userViews.some((view) => view.id === activeView.id)
      ? [
          {
            id: 'delete-view',
            label: 'Delete this view',
            icon: <Trash2 size={16} />,
            onSelect: () => void removeView(activeView),
          },
        ]
      : []),
  ]

  const reloadQuiet = async (quiet = false) => {
    await load(quiet)
  }
  /** The header's project switcher and the Overview's rows: the view on screen stays, for the other project. */
  const pickScope = (id: string | null) => setScope(id)
  const openBoardOf = (project: string, list?: 'list') => {
    if (project === '') {
      setScope(null)
      setActiveViewId(ALL_VIEW.id)
      setFilters({ ...EMPTY_FILTERS, projects: [''] })
    } else {
      setScope(project)
      // The No project shortcut's filter would leave a named project's board empty.
      if (filters.projects.includes(''))
        setFilters({ ...filters, projects: filters.projects.filter((id) => id !== '') })
    }
    if (list) setLayout('list')
    setView('board')
  }
  const newTicketButton = narrow ? (
    <IconAction label={newLabel} onClick={() => setCreating({ status: newStatus })} variant="default">
      <Plus size={16} />
    </IconAction>
  ) : (
    <ShadcnButton onClick={() => setCreating({ status: newStatus })} size="sm" type="button">
      <Plus size={16} />
      New ticket
    </ShadcnButton>
  )
  const projectActions = narrow ? (
    <IconAction label="New project" onClick={() => setCreatingProject(true)} variant="default">
      <Plus size={16} />
    </IconAction>
  ) : (
    <>
      <ShadcnButton disabled={!data} onClick={() => setConverting(true)} size="sm" type="button" variant="ghost">
        <Tag size={16} />
        Create from a label
      </ShadcnButton>
      <ShadcnButton onClick={() => setCreatingProject(true)} size="sm" type="button">
        <Plus size={16} />
        New project
      </ShadcnButton>
    </>
  )

  return (
    <PageShell className="kb kb-shell kb-hub" data-narrow={narrow ? 'true' : undefined} ref={narrowRef}>
      <PageHeader
        actions={
          <>
            <InboxBell agents={agents} host={host} onOpen={openDialog} />
            {view === 'overview' && !scope ? projectActions : newTicketButton}
          </>
        }
        icon={view === 'overview' && !scope ? <Folder size={16} /> : <Columns3 size={16} />}
        menu={
          view === 'board'
            ? headerMenu
            : [
                { id: 'refresh', label: 'Refresh', icon: <RefreshCw size={16} />, onSelect: () => void load() },
                ...teamMenu,
              ]
        }
        onClose={onRequestClose}
        title={
          <span className="kb-hub-title">
            <BoardSwitcher />
            <ProjectSwitcher
              onChange={pickScope}
              onNewProject={() => setCreatingProject(true)}
              onOpenReleases={canOpenPane ? () => host.panels?.open({ pageId: RELEASES_PAGE_ID }) : undefined}
              projects={projects}
              totals={allTickets.length}
              value={scope}
            />
          </span>
        }
      >
        <HubTabs narrow={narrow} onChange={setView} value={view} />
      </PageHeader>
      <TeamBoardBar />
      <PageMain>
        {view === 'overview' ? (
          <div className="kb-plan kb-hub-overview" data-narrow={narrow ? 'true' : undefined}>
            <ProjectsOverview
              agents={agents}
              announce={announce}
              data={data}
              error={loadError}
              host={host}
              loading={loading}
              onConvert={() => setConverting(true)}
              onNewProject={() => setCreatingProject(true)}
              onOpenBoard={openBoardOf}
              onOpenTicket={openDialog}
              onSelect={pickScope}
              project={scope}
              reload={reloadQuiet}
            />
          </div>
        ) : null}
        {view === 'tree' ? (
          data ? (
            <TreeView
              agents={agents}
              data={data}
              host={host}
              onOpenProject={(id) => {
                setScope(id)
              }}
              onOpenTicket={openDialog}
              paneKey={paneKey}
              project={scope}
              screen={`ext:${entry === 'projects' ? PROJECTS_PAGE_ID : BOARD_PAGE_ID}`}
            />
          ) : loadError ? (
            <Notice
              actionLabel="Retry"
              detail={loadError}
              onAction={() => void load()}
              title="The board could not be read"
            />
          ) : (
            <BoardSkeleton />
          )
        ) : null}
        {view === 'board' ? (
          <div
            className="kb-board tw:bg-neutral-100 tw:dark:bg-black"
            data-autofocus=""
            data-narrow={narrow ? 'true' : undefined}
            tabIndex={-1}
          >
            {loadError ? (
              <Notice
                actionLabel="Retry"
                detail={loadError}
                onAction={() => void load()}
                title="The board could not be read"
              />
            ) : null}

            {notice ? (
              <Notice
                actionLabel="Dismiss"
                detail={notice.detail}
                onAction={() => setActionError(null)}
                title={notice.headline}
              />
            ) : null}

            {loading && !data ? <BoardSkeleton /> : null}

            {data && columns.length === 0 ? (
              <Empty
                action={
                  <ShadcnButton onClick={() => setCreating({ status: data.default_status })} size="sm" type="button">
                    <Plus size={16} />
                    New ticket
                  </ShadcnButton>
                }
                description="The kanban configuration declares no columns yet. Add one in settings."
                icon={Columns3}
                title="No columns configured"
              />
            ) : null}

            {data && columns.length > 0 ? (
              <>
                <div aria-label="Board controls" className={SUBBAR} role="toolbar">
                  {/* No room beside the search and filters: the header's menu has them too. */}
                  {narrow ? null : (
                    <ViewTabs
                      activeId={activeView.id}
                      counts={viewCounts}
                      edited={edited}
                      onSelect={selectView}
                      views={views}
                    />
                  )}
                  {controls}
                </div>
              </>
            ) : null}

            {data && columns.length > 0 && layout === 'list' ? (
              <TicketList
                agents={agents}
                columns={columns}
                ctx={ctx}
                highlightLabels={filters.labels}
                host={host}
                labels={allLabels(tickets)}
                narrow={narrow}
                onError={setActionError}
                onAdd={(status: string) => setCreating({ status })}
                onOpenTicket={openDialog}
                doneStatus={doneStatus}
                canceledStatus={canceledStatus}
                projects={projects}
                releases={releases}
                subtasks={subtasks}
                onUpdated={(updated: Ticket[]) => {
                  setActionError(null)
                  for (const ticket of updated) {
                    noteOwnWrite(ticket)
                    write(summarizeTicket(ticket))
                  }
                }}
                priorities={priorities}
                tickets={shown}
              />
            ) : null}

            {data && columns.length > 0 && layout === 'board' && narrow ? (
              <>
                <ShadcnTabs
                  className="kb-lane-tabs"
                  onValueChange={setActiveLane}
                  value={visibleLane?.id ?? columns[0].id}
                >
                  <ShadcnTabsList variant="line">
                    {columns.map((column) => (
                      <ShadcnTabsTrigger key={column.id} value={column.id}>
                        {column.label}
                        <span className="kb-column__count">{laneCount(column)}</span>
                      </ShadcnTabsTrigger>
                    ))}
                  </ShadcnTabsList>
                </ShadcnTabs>
                {group !== 'none' && drag ? <DragLine message={dragMessage} /> : null}
                {group === 'none' ? (
                  <div className={`kb-columns ${COLUMNS} tw:pt-2 tw:*:max-w-none tw:*:flex-auto`} data-single="true">
                    {visibleLane ? renderLane(visibleLane, false) : null}
                  </div>
                ) : visibleLane ? (
                  <SwimlaneSections {...swimProps} column={visibleLane} showEmpty={showEmpty} />
                ) : null}
              </>
            ) : null}

            {data && columns.length > 0 && layout === 'board' && !narrow && group === 'none' ? (
              <div
                className={`kb-columns ${COLUMNS}`}
                data-edge-left={scrollEdges.left ? 'true' : undefined}
                data-edge-right={scrollEdges.right ? 'true' : undefined}
                ref={boardScrollRef}
              >
                {columns.map((column) => renderLane(column, true))}
              </div>
            ) : null}

            {data && columns.length > 0 && layout === 'board' && !narrow && group !== 'none' ? (
              <>
                {drag ? <DragLine message={dragMessage} /> : null}
                <SwimlaneGrid
                  {...swimProps}
                  canceledStatus={canceledStatus}
                  doneStatus={doneStatus}
                  columnCount={laneCount}
                  onAddInColumn={(column) => setCreating({ status: column.id })}
                />
              </>
            ) : null}
          </div>
        ) : null}
      </PageMain>

      <SaveViewDialog onOpenChange={setSavingView} onSave={saveView} open={savingView} />
      {confirmDialog}
      <CreateTicketDialog
        agents={agents}
        columns={columns}
        defaultStatus={creating?.status ?? data?.default_status ?? 'backlog'}
        doneStatus={doneStatus}
        canceledStatus={canceledStatus}
        defaults={
          creating
            ? scopeId && creating.project === undefined
              ? { ...creating, project: scopeId }
              : creating
            : undefined
        }
        host={host}
        onCreated={(ticket, options) => {
          setActionError(null)
          noteOwnWrite(ticket)
          write(summarizeTicket(ticket))
          if (options?.keepOpen) return
          setCreating(null)
          openDialog(ticket.key)
        }}
        onOpenChange={(open) => {
          if (!open) setCreating(null)
        }}
        open={creating !== null}
        priorities={data?.priorities ?? ['low', 'medium', 'high', 'urgent']}
      />
      <TicketDialog
        agents={agents}
        canceledStatus={canceledStatus}
        columns={columns}
        commands={commands}
        doneStatus={doneStatus}
        host={host}
        onClose={() => setDialogTicket(null)}
        onOpenTicket={openDialog}
        order={dialogOrder}
        priorities={priorities}
        ticketId={dialogTicket}
      />
      <NewProjectDialog
        agents={agents}
        host={host}
        onCreated={(project) => {
          setCreatingProject(false)
          setScope(project.id)
          setView('overview')
          // The dialog announced the write, and the board reads itself on that (one read, not two racing).
          announce(`Created ${project.name}`)
        }}
        onOpenChange={setCreatingProject}
        open={creatingProject}
      />
      {data ? (
        <ConvertDialog
          data={data}
          host={host}
          into="project"
          onDone={(outcome) => {
            const first = outcome.entities[0]
            if (first) {
              setScope(first.id)
              setView('overview')
            }
            // Read on the dialog's plan-changed announcement, as above.
            announce(outcome.text)
          }}
          onOpenChange={setConverting}
          open={converting}
        />
      ) : null}
      <LiveRegion announcement={announcement} />
    </PageShell>
  )
})
