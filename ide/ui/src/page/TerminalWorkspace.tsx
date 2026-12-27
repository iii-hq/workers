import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
  IconButton,
  type PageCommandsApi,
  Toolbar,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  useConfirm,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { Columns2, Ellipsis, Pencil, Plus, Rows2, SquareTerminal, Trash2, X } from '@iii-workers/icons'
import {
  type CSSProperties,
  type Dispatch,
  forwardRef,
  type ReactNode,
  memo,
  useCallback,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
} from 'react'
import type { ChatRef } from './chat-terminals'
import { TerminalFindBar } from './TerminalFindBar'
import { TerminalPane } from './TerminalPane'
import { useTerminalCommands } from './terminal-commands'
import type { OpenTerminalFile } from './terminal-files'
import {
  clampSplitRatio,
  countTerminalPanes,
  MAX_TERMINAL_PANES_PER_TAB,
  MAX_TERMINAL_SESSIONS,
  type TerminalLayoutItem,
  type TerminalLayoutNode,
  type TerminalPaneState,
  type TerminalTabState,
  terminalLayoutItems,
  type TerminalWorkspaceAction,
  type TerminalWorkspaceState,
} from './terminal-layout'
import {
  type LocalTerminalLease,
  loadRecoverableTerminalLeases,
  reclaimableLease,
} from './terminal-leases'
import {
  type TerminalOutputRouter,
  terminalOutputRouterHost,
} from './terminal-output-router'
import {
  reclaimTerminalLease,
  type TerminalSession,
  useTerminalSession,
} from './terminal-session'
import { useSplitDrag } from '@iii-dev/console-ui/hooks'
import {
  createTerminalConnectionCoordinator,
  type TerminalConnectionCoordinator,
} from './terminal-session-state'
import { terminalOpenedByHand, writingOutside } from './terminal-view'

export interface TerminalWorkspaceProps {
  state: TerminalWorkspaceState
  dispatch: Dispatch<TerminalWorkspaceAction>
  root: string
  visible: boolean
  /**
   * Out of sight but still mounted: every session stays attached and every
   * xterm keeps its scrollback, so showing it again costs nothing.
   */
  hidden?: boolean
  /** The page is narrow: side-by-side splits stack top to bottom. */
  narrow?: boolean
  router: TerminalOutputRouter | null
  leaseStore: Storage | null
  storageKey: string
  connectionCoordinators: Map<string, TerminalConnectionCoordinator>
  chatRef?: ChatRef
  /** Shows a file that was clicked in a terminal. */
  openFile?: OpenTerminalFile
  /** Rows the panel adds to the end of the terminal menu (position, hide). */
  menuItems?: ReactNode
  /** The page's commands: the keys for new, split, close and switching. */
  commands?: PageCommandsApi
  /** Something else shares the page: the keys count only from a terminal. */
  keysFromTerminalOnly?: boolean
}

export interface TerminalWorkspaceHandle {
  closeDisconnected(): Promise<void>
  /** Gives the keyboard to the pane used last. */
  focus(): void
}

/**
 * What every pane shares. Nothing in it changes with a tab, a focus or a
 * drag, so a memoized pane re-renders only when its own props do.
 */
interface PaneContext {
  dispatch: Dispatch<TerminalWorkspaceAction>
  visible: boolean
  router: TerminalOutputRouter | null
  leaseStore: Storage | null
  storageKey: string
  chatRef?: ChatRef
  openFile?: OpenTerminalFile
  registerSession: (paneId: string, session: TerminalSession | null) => void
  closeFind: () => void
  closePane: (paneId: string) => Promise<void>
  removePane: (paneId: string) => void
  connectionCoordinator: (paneId: string) => TerminalConnectionCoordinator
}

/** The pane that is searched, and how often find was asked for there. */
type Finding = { paneId: string; id: number }

type SplitDrag = { splitId: string; ratio: number }

/** Half the split handle's 5px: an inner pane edge leaves it to the handle. */
const HALF_HANDLE_PX = 2.5

let generatedId = 0

function createId(prefix: string): string {
  generatedId += 1
  return `${prefix}-${Date.now().toString(36)}-${generatedId.toString(36)}`
}

function paneIdsInLayout(node: TerminalLayoutNode): string[] {
  if (node.type === 'pane') return [node.paneId]
  return [...paneIdsInLayout(node.first), ...paneIdsInLayout(node.second)]
}

function activeTab(state: TerminalWorkspaceState) {
  return state.tabs.find((tab) => tab.id === state.activeTabId) ?? null
}

export async function reconcileTerminalWorkspaceLeases(
  leases: readonly LocalTerminalLease[],
  paneIds: ReadonlySet<string>,
  reclaim: (lease: LocalTerminalLease) => Promise<string | null>,
): Promise<string[]> {
  const orphans = leases.filter((lease) => !paneIds.has(lease.paneId))
  const results = await Promise.allSettled(
    orphans.map(async (lease) => reclaim(lease)),
  )
  return results.flatMap((result) => {
    if (result.status === 'rejected') return [errorMessage(result.reason)]
    return result.value ? [result.value] : []
  })
}

/**
 * Closes the panes' shells all at once, since each close waits for its shell
 * to die, and settles before anything is removed: removing panes one by one
 * re-laid the tab out around the ones still closing. `closed` is what the
 * caller removes; what failed stays. `messages` holds every warning and error.
 */
export async function closeTerminalPanes(
  paneIds: readonly string[],
  closePty: (paneId: string) => Promise<string | null>,
): Promise<{ closed: string[]; messages: string[] }> {
  const results = await Promise.allSettled(
    paneIds.map(async (paneId) => closePty(paneId)),
  )
  const closed: string[] = []
  const messages: string[] = []
  results.forEach((result, index) => {
    if (result.status === 'rejected') {
      messages.push(errorMessage(result.reason))
      return
    }
    closed.push(paneIds[index])
    if (result.value) messages.push(result.value)
  })
  return { closed, messages }
}

export function pruneTerminalConnectionCoordinators(
  coordinators: Map<string, TerminalConnectionCoordinator>,
  paneIds: ReadonlySet<string>,
): void {
  for (const paneId of coordinators.keys()) {
    if (!paneIds.has(paneId)) coordinators.delete(paneId)
  }
}

/** Where a pane sits in its tab, clear of the handles along its inner edges. */
function paneStyle(
  left: number,
  top: number,
  width: number,
  height: number,
): CSSProperties {
  const gaps = (start: number, size: number) => ({
    before: start > 0 ? HALF_HANDLE_PX : 0,
    after: start + size < 1 - 1e-6 ? HALF_HANDLE_PX : 0,
  })
  const x = gaps(left, width)
  const y = gaps(top, height)
  return {
    left: `calc(${left * 100}% + ${x.before}px)`,
    top: `calc(${top * 100}% + ${y.before}px)`,
    width: `calc(${width * 100}% - ${x.before + x.after}px)`,
    height: `calc(${height * 100}% - ${y.before + y.after}px)`,
  }
}

const TerminalPaneSlot = memo(function TerminalPaneSlot({
  paneId,
  cwd,
  focused,
  docked,
  findId,
  splitDisabled,
  left,
  top,
  width,
  height,
  context,
}: {
  paneId: string
  cwd: string
  focused: boolean
  docked: boolean
  /** The find bar is open over this pane; see `TerminalFindBar.focusId`. */
  findId: number | null
  splitDisabled: boolean
  left: number
  top: number
  width: number
  height: number
  context: PaneContext
}) {
  const session = useTerminalSession({
    paneId,
    root: cwd,
    visible: context.visible,
    router: context.router,
    leaseStore: context.leaseStore,
    storageKey: context.storageKey,
    connectionCoordinator: context.connectionCoordinator(paneId),
    chatRef: context.chatRef,
    openFile: context.openFile,
  })

  useEffect(() => {
    context.registerSession(paneId, session)
    return () => context.registerSession(paneId, null)
  }, [context, paneId, session])

  const split = (direction: 'horizontal' | 'vertical') => {
    terminalOpenedByHand()
    context.dispatch({
      type: 'pane-split',
      paneId,
      newPaneId: createId('pane'),
      splitId: createId('split'),
      direction,
    })
  }

  return (
    <div
      className={`shui-terminal-pane-slot${focused ? ' focused' : ''}`}
      data-terminal-pane-id={paneId}
      style={paneStyle(left, top, width, height)}
      // Captured: the terminal keeps a press on a link to itself.
      onPointerDownCapture={() => context.dispatch({ type: 'pane-focused', paneId })}
    >
      <TerminalPane
        session={session}
        docked={docked}
        find={
          findId === null ? null : <TerminalFindBar session={session} focusId={findId} onClose={context.closeFind} />
        }
        actions={
          <>
            <Tooltip>
              <TooltipTrigger
                render={
                  <button
                    type="button"
                    className="shui-terminal-action"
                    onClick={() => split('horizontal')}
                    aria-label="Split right"
                    disabled={splitDisabled}
                  >
                    <Columns2 aria-hidden />
                  </button>
                }
              />
              <TooltipContent side="bottom">Split right</TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger
                render={
                  <button
                    type="button"
                    className="shui-terminal-action"
                    onClick={() => split('vertical')}
                    aria-label="Split down"
                    disabled={splitDisabled}
                  >
                    <Rows2 aria-hidden />
                  </button>
                }
              />
              <TooltipContent side="bottom">Split down</TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger
                render={
                  <button
                    type="button"
                    className="shui-terminal-action"
                    onClick={() => {
                      if (session.status === 'disconnected') {
                        session.forget()
                        context.removePane(paneId)
                        return
                      }
                      void context.closePane(paneId)
                    }}
                    aria-label={
                      session.status === 'disconnected'
                        ? 'Remove terminal pane'
                        : 'Close terminal pane'
                    }
                  >
                    <X aria-hidden />
                  </button>
                }
              />
              <TooltipContent side="bottom">{
              session.status === 'disconnected'
                ? 'Remove terminal pane'
                : 'Close terminal pane'
            }</TooltipContent>
            </Tooltip>
          </>
        }
      />
    </div>
  )
})

function percent(fraction: number): string {
  return `${fraction * 100}%`
}

function TerminalSplitHandle({
  item,
  dispatch,
  onDrag,
}: {
  item: Extract<TerminalLayoutItem, { type: 'separator' }>
  dispatch: Dispatch<TerminalWorkspaceAction>
  onDrag: (drag: SplitDrag | null) => void
}) {
  const { split, direction, ratio, rect } = item
  const horizontal = direction === 'horizontal'

  const resize = (next: number) => {
    dispatch({ type: 'split-resized', splitId: split.id, ratio: next })
  }
  // A drag moves the split in its tab and tells the page once, on release.
  const dragRatioRef = useRef<number | null>(null)
  const commitDrag = () => {
    const next = dragRatioRef.current
    if (next === null) return
    dragRatioRef.current = null
    resize(next)
    onDrag(null)
  }

  const resizer = useSplitDrag<{ ratio: number; size: number }>({
    horizontal,
    begin: (event) => {
      // The split's share of the tab's area, in pixels along the drag.
      const area = event.currentTarget.parentElement?.getBoundingClientRect()
      const size = horizontal
        ? (area?.width ?? 0) * rect.width
        : (area?.height ?? 0) * rect.height
      return size ? { ratio: split.ratio, size } : null
    },
    move: (origin, delta) => {
      const next = clampSplitRatio(origin.ratio + delta / origin.size)
      dragRatioRef.current = next
      onDrag({ splitId: split.id, ratio: next })
    },
    step: (towards) => resize(split.ratio + towards * 0.05),
  })

  const at = horizontal
    ? rect.left + rect.width * ratio
    : rect.top + rect.height * ratio
  const style: CSSProperties = horizontal
    ? {
        left: percent(at),
        top: percent(rect.top),
        height: percent(rect.height),
      }
    : {
        top: percent(at),
        left: percent(rect.left),
        width: percent(rect.width),
      }

  return (
    // biome-ignore lint/a11y/useSemanticElements: this is an interactive range separator, not a static thematic break.
    <div
      role="separator"
      tabIndex={0}
      className={`shui-terminal-split-separator ${direction}`}
      style={style}
      aria-label={`Resize ${direction} terminal split`}
      aria-orientation={horizontal ? 'vertical' : 'horizontal'}
      aria-valuemin={20}
      aria-valuemax={80}
      aria-valuenow={Math.round(ratio * 100)}
      {...resizer}
      onPointerUp={(event) => {
        resizer.onPointerUp(event)
        commitDrag()
      }}
      onPointerCancel={(event) => {
        resizer.onPointerCancel(event)
        commitDrag()
      }}
      onLostPointerCapture={(event) => {
        resizer.onLostPointerCapture(event)
        commitDrag()
      }}
    />
  )
}

/**
 * One tab's panes and split handles, flat and keyed by id (see
 * `terminalLayoutItems`). Every tab stays mounted, the inactive ones hidden,
 * so switching tabs detaches nothing and replays nothing.
 */
const TerminalTabLayout = memo(function TerminalTabLayout({
  layout,
  hidden,
  focusedPaneId,
  finding,
  panes,
  root,
  sessionsFull,
  stacked,
  context,
}: {
  layout: TerminalLayoutNode
  hidden: boolean
  focusedPaneId: string | null
  finding: Finding | null
  panes: Record<string, TerminalPaneState>
  root: string
  sessionsFull: boolean
  stacked: boolean
  context: PaneContext
}) {
  // Held here, not on the page: a pointer move redraws this tab alone, and
  // of its panes only the ones the move resizes.
  const [drag, setDrag] = useState<SplitDrag | null>(null)
  const paneCount = countTerminalPanes(layout)
  const splitDisabled =
    sessionsFull || paneCount >= MAX_TERMINAL_PANES_PER_TAB

  return (
    <div className="shui-terminal-tab-layout" hidden={hidden}>
      {terminalLayoutItems(layout, { stacked, drag }).map((item) =>
        item.type === 'pane' ? (
          <TerminalPaneSlot
            key={`pane:${item.paneId}`}
            paneId={item.paneId}
            cwd={panes[item.paneId]?.cwd ?? root}
            focused={item.paneId === focusedPaneId}
            docked={paneCount > 1}
            findId={finding?.paneId === item.paneId ? finding.id : null}
            splitDisabled={splitDisabled}
            left={item.rect.left}
            top={item.rect.top}
            width={item.rect.width}
            height={item.rect.height}
            context={context}
          />
        ) : (
          <TerminalSplitHandle
            key={`split:${item.split.id}`}
            item={item}
            dispatch={context.dispatch}
            onDrag={setDrag}
          />
        ),
      )}
    </div>
  )
})

export const TerminalWorkspace = forwardRef<
  TerminalWorkspaceHandle,
  TerminalWorkspaceProps
>(function TerminalWorkspace(
  {
    state,
    dispatch,
    root,
    visible,
    hidden = false,
    narrow = false,
    router,
    leaseStore,
    storageKey,
    connectionCoordinators,
    chatRef,
    openFile,
    menuItems,
    commands,
    keysFromTerminalOnly = false,
  },
  ref,
) {
  const sessionsRef = useRef(new Map<string, TerminalSession>())
  const orphanReclaimsRef = useRef(
    new Map<string, Promise<string | null>>(),
  )
  const [editingTabId, setEditingTabId] = useState<string | null>(null)
  const renamingFromMenu = useRef(false)
  const [editingTitle, setEditingTitle] = useState('')
  const [error, setError] = useState<string | null>(null)
  const { confirm, dialog } = useConfirm()
  const selectedTab = activeTab(state)
  const totalPaneCount = Object.keys(state.panes).length

  const registerSession = useCallback(
    (paneId: string, session: TerminalSession | null) => {
      if (session) {
        sessionsRef.current.set(paneId, session)
      } else {
        sessionsRef.current.delete(paneId)
      }
    },
    [],
  )

  const connectionCoordinator = useCallback(
    (paneId: string) => {
      const existing = connectionCoordinators.get(paneId)
      if (existing) return existing
      const created = createTerminalConnectionCoordinator()
      connectionCoordinators.set(paneId, created)
      return created
    },
    [connectionCoordinators],
  )

  const closePty = useCallback(
    async (paneId: string): Promise<string | null> => {
      const session = sessionsRef.current.get(paneId)
      if (session) {
        return session.close()
      }
      if (!router) return null
      const lease = loadRecoverableTerminalLeases(leaseStore, storageKey).find(
        (entry) => entry.paneId === paneId,
      )
      if (!lease) return null
      return reclaimTerminalLease(
        terminalOutputRouterHost(router),
        router,
        reclaimableLease(leaseStore, storageKey, lease),
        { byHand: true },
      )
    },
    [leaseStore, router, storageKey],
  )

  useEffect(() => {
    const paneIds = new Set(Object.keys(state.panes))
    pruneTerminalConnectionCoordinators(connectionCoordinators, paneIds)
    // A chat's shell is ended by hand only. Its leases that lost their pane
    // get one again when the dock opens (`useChatTerminals`).
    if (!router || !visible || chatRef?.current) return
    let cancelled = false
    const host = terminalOutputRouterHost(router)
    const leases = loadRecoverableTerminalLeases(leaseStore, storageKey)
    void reconcileTerminalWorkspaceLeases(leases, paneIds, (lease) => {
      const existing = orphanReclaimsRef.current.get(lease.sessionId)
      if (existing) return existing
      const reclaim = reclaimTerminalLease(
        host,
        router,
        reclaimableLease(leaseStore, storageKey, lease),
      ).finally(() => {
        orphanReclaimsRef.current.delete(lease.sessionId)
      })
      orphanReclaimsRef.current.set(lease.sessionId, reclaim)
      return reclaim
    }).then((warnings) => {
      if (!cancelled && warnings.length > 0) setError(warnings.join('; '))
    })
    return () => {
      cancelled = true
    }
  }, [
    chatRef,
    connectionCoordinators,
    leaseStore,
    router,
    state.panes,
    storageKey,
    visible,
  ])

  // The closed panes leave in one render: React batches these dispatches.
  const closePanes = useCallback(
    async (paneIds: readonly string[]) => {
      setError(null)
      const { closed, messages } = await closeTerminalPanes(paneIds, closePty)
      for (const paneId of closed) dispatch({ type: 'pane-closed', paneId })
      if (messages.length > 0) setError(messages.join('; '))
    },
    [closePty, dispatch],
  )

  const closePane = useCallback(
    (paneId: string) => closePanes([paneId]),
    [closePanes],
  )

  const removePane = useCallback(
    (paneId: string) => dispatch({ type: 'pane-closed', paneId }),
    [dispatch],
  )

  const closeTab = useCallback(
    async (tabId: string) => {
      const tab = state.tabs.find((entry) => entry.id === tabId)
      if (!tab) return
      const paneIds = paneIdsInLayout(tab.layout)
      if (
        !(await confirm({
          title:
            paneIds.length === 1
              ? `Close "${tab.title}" and its terminal session?`
              : `Close "${tab.title}" and its ${paneIds.length} terminal sessions?`,
          description: 'Anything still running in them is stopped.',
          confirmLabel: paneIds.length === 1 ? 'Close terminal' : 'Close terminals',
        }))
      ) {
        return
      }
      await closePanes(paneIds)
    },
    [closePanes, state.tabs, confirm],
  )

  // Every tab's panes are mounted and attached, so a pane in a background
  // tab is not disconnected: only a pane whose session says so is (or one
  // with no session, which never attached).
  const closeDisconnected = useCallback(async () => {
    const ended: string[] = []
    const messages: string[] = []
    for (const paneId of Object.keys(state.panes)) {
      const session = sessionsRef.current.get(paneId)
      if (session?.status === 'disconnected' || session?.status === 'error') {
        // Disconnected, or errored because another window took the terminal
        // over: its program may still be running there, so only this window's
        // pane goes (as with its own X). Adopting and closing it would end a
        // build that is running somewhere else.
        try {
          session.forget()
        } catch (error) {
          messages.push(errorMessage(error))
        }
        removePane(paneId)
      } else if (session === undefined || session.status === 'exited') {
        ended.push(paneId)
      }
    }
    await closePanes(ended)
    if (messages.length > 0) {
      setError((shown) => [shown, ...messages].filter(Boolean).join('; '))
    }
  }, [closePanes, removePane, state.panes])

  const focusedPaneIdRef = useRef(state.focusedPaneId)
  focusedPaneIdRef.current = state.focusedPaneId
  useImperativeHandle(
    ref,
    () => ({
      closeDisconnected,
      focus: () => {
        const paneId = focusedPaneIdRef.current
        if (paneId) sessionsRef.current.get(paneId)?.focus()
      },
    }),
    [closeDisconnected],
  )

  const [finding, setFinding] = useState<Finding | null>(null)
  const closeFind = useCallback(() => setFinding(null), [])

  const context = useMemo<PaneContext>(
    () => ({
      closeFind,
      dispatch,
      visible,
      router,
      leaseStore,
      storageKey,
      chatRef,
      openFile,
      registerSession,
      closePane,
      removePane,
      connectionCoordinator,
    }),
    [
      chatRef,
      closeFind,
      closePane,
      connectionCoordinator,
      dispatch,
      leaseStore,
      openFile,
      registerSession,
      removePane,
      router,
      storageKey,
      visible,
    ],
  )

  // Mounting a terminal used to focus it. Panes now stay mounted while the
  // panel is hidden, so showing it hands the keyboard to the focused pane.
  const workspaceRef = useRef<HTMLDivElement>(null)
  const shownBefore = useRef(false)
  useEffect(() => {
    // On screen from the start, each terminal decides for itself as it loads
    // (`mayTakeFocus`): after a reload nobody has asked for the keyboard.
    const first = !shownBefore.current
    shownBefore.current = true
    if (hidden || first) return
    const frame = window.requestAnimationFrame(() => {
      // Another window may have brought it to the front: the layout is shared.
      if (writingOutside(workspaceRef.current?.closest('[data-iii-ui]') ?? null)) return
      const paneId = focusedPaneIdRef.current
      if (paneId) sessionsRef.current.get(paneId)?.focus()
    })
    return () => window.cancelAnimationFrame(frame)
  }, [hidden])

  // The same for a tab: its panes were there all along, hidden, so a click
  // that brings one forward focuses the pane the tab opens on.
  const selectTab = (tab: TerminalTabState) => {
    const switching = tab.id !== state.activeTabId
    dispatch({ type: 'tab-selected', tabId: tab.id })
    // Not on the tab already in front: its double click is a rename.
    if (!switching) return
    const paneId = paneIdsInLayout(tab.layout)[0]
    window.requestAnimationFrame(() => sessionsRef.current.get(paneId)?.focus())
  }

  const createTab = () => {
    terminalOpenedByHand()
    dispatch({
      type: 'tab-created',
      tabId: createId('tab'),
      paneId: createId('pane'),
      root,
    })
  }

  const focusSoon = () => {
    window.requestAnimationFrame(() => {
      const paneId = focusedPaneIdRef.current
      if (paneId) sessionsRef.current.get(paneId)?.focus()
    })
  }
  useTerminalCommands(
    commands,
    {
      create: () => {
        if (totalPaneCount < MAX_TERMINAL_SESSIONS) createTab()
      },
      split: (direction) => {
        if (
          !selectedTab ||
          !state.focusedPaneId ||
          totalPaneCount >= MAX_TERMINAL_SESSIONS ||
          countTerminalPanes(selectedTab.layout) >= MAX_TERMINAL_PANES_PER_TAB
        )
          return
        terminalOpenedByHand()
        dispatch({
          type: 'pane-split',
          paneId: state.focusedPaneId,
          newPaneId: createId('pane'),
          splitId: createId('split'),
          direction,
        })
      },
      close: () => {
        if (!selectedTab || !state.focusedPaneId) return
        const closing =
          countTerminalPanes(selectedTab.layout) === 1
            ? closeTab(selectedTab.id)
            : closePane(state.focusedPaneId)
        void closing.then(focusSoon)
      },
      canFind: () => sessionsRef.current.get(state.focusedPaneId ?? '')?.canFind() ?? false,
      find: () => {
        const { focusedPaneId: paneId } = state
        if (paneId) setFinding((last) => ({ paneId, id: last?.paneId === paneId ? last.id + 1 : 0 }))
      },
      step: (delta) => {
        const at = state.tabs.findIndex((tab) => tab.id === state.activeTabId)
        const next = state.tabs[(at + delta + state.tabs.length) % state.tabs.length]
        if (next) selectTab(next)
      },
    },
    workspaceRef,
    keysFromTerminalOnly,
  )

  const beginRename = (tabId: string, title: string) => {
    setEditingTabId(tabId)
    setEditingTitle(title)
  }

  const commitRename = () => {
    if (editingTabId && editingTitle.trim()) {
      dispatch({
        type: 'tab-renamed',
        tabId: editingTabId,
        title: editingTitle.trim(),
      })
    }
    setEditingTabId(null)
  }

  return (
    <div ref={workspaceRef} className="shui-terminal-workspace">
      {dialog}
      <Toolbar
        className="shui-terminal-tabs"
        aria-label="Terminals"
        end={
          <>
            <Tooltip>
              <TooltipTrigger
                render={
                  <button
                    type="button"
                    className="shui-terminal-action"
                    onClick={createTab}
                    aria-label="New terminal"
                    disabled={totalPaneCount >= MAX_TERMINAL_SESSIONS}
                  >
                    <Plus aria-hidden />
                  </button>
                }
              />
              <TooltipContent side="bottom">New terminal</TooltipContent>
            </Tooltip>
            {/* Everything else about the terminals lives behind one menu, so
                the strip stays a name and two buttons at any width. */}
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <IconButton label="Terminal options" className="shui-terminal-action">
                  <Ellipsis aria-hidden />
                </IconButton>
              </DropdownMenuTrigger>
              <DropdownMenuContent
                align="end"
                className="shui-terminal-menu"
                onCloseAutoFocus={(event) => {
                  // Rename puts focus in the name field; the menu must not take it back.
                  if (renamingFromMenu.current) {
                    renamingFromMenu.current = false
                    event.preventDefault()
                  }
                }}
              >
                <DropdownMenuRadioGroup
                  value={state.activeTabId ?? ''}
                  onValueChange={(id) => {
                    const tab = state.tabs.find((candidate) => candidate.id === id)
                    if (tab) selectTab(tab)
                  }}
                >
                  <DropdownMenuLabel>Terminals</DropdownMenuLabel>
                  {state.tabs.map((tab) => (
                    <DropdownMenuRadioItem key={tab.id} value={tab.id}>
                      <SquareTerminal aria-hidden />
                      <span className="shui-terminal-menu-name">{tab.title}</span>
                    </DropdownMenuRadioItem>
                  ))}
                </DropdownMenuRadioGroup>
                <DropdownMenuItem disabled={totalPaneCount >= MAX_TERMINAL_SESSIONS} onSelect={createTab}>
                  <Plus aria-hidden />
                  New terminal
                </DropdownMenuItem>
                {selectedTab ? (
                  <>
                    <DropdownMenuItem
                      onSelect={() => {
                        renamingFromMenu.current = true
                        beginRename(selectedTab.id, selectedTab.title)
                      }}
                    >
                      <Pencil aria-hidden />
                      Rename {selectedTab.title}…
                    </DropdownMenuItem>
                    <DropdownMenuItem onSelect={() => void closeTab(selectedTab.id)}>
                      <X aria-hidden />
                      Close {selectedTab.title}
                    </DropdownMenuItem>
                  </>
                ) : null}
                <DropdownMenuItem onSelect={() => void closeDisconnected()}>
                  <Trash2 aria-hidden />
                  Close disconnected terminals
                </DropdownMenuItem>
                {menuItems}
              </DropdownMenuContent>
            </DropdownMenu>
          </>
        }
      >
        {/* Every terminal is a tab in the strip, as in VS Code's panel: the
            one in front on the selected fill, a close on each, double-click
            to rename. The menu keeps the same list for keyboards and
            narrow strips. */}
        <div className="shui-terminal-tab-row" role="tablist" aria-label="Open terminals">
          {state.tabs.map((tab) => {
            const active = tab.id === state.activeTabId
            if (editingTabId === tab.id) {
              return (
                <input
                  key={tab.id}
                  ref={(input) => input?.focus()}
                  className="shui-terminal-tab-input"
                  aria-label="Rename terminal"
                  value={editingTitle}
                  onChange={(event) => setEditingTitle(event.target.value)}
                  onBlur={commitRename}
                  onKeyDown={(event) => {
                    if (event.key === 'Enter') commitRename()
                    if (event.key === 'Escape') setEditingTabId(null)
                  }}
                />
              )
            }
            return (
              <div key={tab.id} className="shui-terminal-tab" data-active={active ? '' : undefined}>
                <button
                  type="button"
                  role="tab"
                  aria-selected={active}
                  className="shui-terminal-tab-open"
                  title="Double-click to rename"
                  onClick={() => selectTab(tab)}
                  onDoubleClick={() => beginRename(tab.id, tab.title)}
                >
                  <SquareTerminal aria-hidden />
                  <span className="label">{tab.title}</span>
                </button>
                <button
                  type="button"
                  className="shui-terminal-tab-close"
                  aria-label={`Close ${tab.title}`}
                  onClick={() => void closeTab(tab.id)}
                >
                  <X aria-hidden />
                </button>
              </div>
            )
          })}
        </div>
      </Toolbar>
      {error ? (
        <div className="shui-terminal-workspace-error">{error}</div>
      ) : null}
      <div className="shui-terminal-layout">
        {state.tabs.map((tab) => {
          const active = tab.id === state.activeTabId
          return (
            <TerminalTabLayout
              key={tab.id}
              layout={tab.layout}
              hidden={!active}
              focusedPaneId={active ? state.focusedPaneId : null}
              finding={finding}
              panes={state.panes}
              root={root}
              sessionsFull={totalPaneCount >= MAX_TERMINAL_SESSIONS}
              stacked={narrow}
              context={context}
            />
          )
        })}
        {selectedTab ? null : (
          <div className="shui-terminal-empty">No terminal sessions</div>
        )}
      </div>
    </div>
  )
})
