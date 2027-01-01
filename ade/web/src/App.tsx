import { AppWindow } from '@iii-workers/icons'
import {
  type CSSProperties,
  Fragment,
  type MutableRefObject,
  type DragEvent as ReactDragEvent,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { ConnectionNotice } from '@/components/ConnectionNotice'
import { ChatPanel } from '@/components/chat/ChatPanel'
import { DecisionSideChat } from '@/components/chat/decision/DecisionSideChat'
import {
  registerDecisionChatWorkspace,
  useDecisionChatBinding,
} from '@/components/chat/decision/host'
import { EmailPrompt } from '@/components/EmailPrompt'
import { EngineDisconnectOverlay } from '@/components/EngineDisconnectOverlay'
import { ExtOverlays } from '@/components/ExtOverlays'
import { EngineHost } from '@/components/engine/EngineHost'
import { OnboardingWizardHost } from '@/components/onboarding/OnboardingWizard'
import { PaletteHost, type PaletteWorkspace } from '@/components/PaletteHost'
import { ShortcutsDialog } from '@/components/ShortcutsDialog'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import { Sheet } from '@/components/ui/Sheet'
import { EmptyPane } from '@/components/workspace/EmptyPane'
import { PaneOwner } from '@/components/workspace/PaneOwner'
import { PaneTabStrip } from '@/components/workspace/PaneTabStrip'
import {
  EdgeAddZone,
  ExpandedPaneBar,
  PanelDragHandle,
  ResizeHandle,
} from '@/components/workspace/pane-controls'
import {
  enqueuePanelCommand,
  type PendingPanelCommand,
} from '@/components/workspace/panel-command-queue'
import {
  dividerForPanel,
  type PanelMotionDirection,
  panelMotionDirection,
} from '@/components/workspace/panel-motion'
import {
  type ScreenOption,
  useScreenOptions,
} from '@/components/workspace/use-screen-options'
import { WorkspaceHeader } from '@/components/workspace/WorkspaceHeader'
import {
  hashForSettingsLanding,
  replaceHash,
  useHashRoute,
} from '@/hooks/use-hash-route'
import { insideDialog, useKeybindings } from '@/hooks/use-keybindings'
import {
  REDUCED_MOTION_QUERY,
  SINGLE_PANEL_QUERY,
  useMediaQuery,
} from '@/hooks/use-media-query'
import { usePanelsFollowChat, useTabLimit } from '@/hooks/use-tab-limit'
import {
  type ThemePreference,
  useTheme,
  useThemePreference,
} from '@/hooks/use-theme'
import {
  type SplitTarget,
  type UseWorkspaceTabsReturn,
  useWorkspaceTabs,
} from '@/hooks/use-workspace-tabs'
import { chatPaneKey } from '@/lib/chat-pane-selection'
import { columnForChat, isSharedScreen } from '@/lib/chat-panels'
import { chatBeside } from '@/lib/chat-panels-view'
import { requestChatDialog } from '@/lib/chat-requests'
import {
  askingChatIn,
  chatOfPanel,
  chatsShownIn,
  notePaneUsed,
} from '@/lib/chats-on-screen'
import { ClosedPagesContext } from '@/lib/closed-pages'
import { armCompletionBell } from '@/lib/completion-bell'
import {
  ConversationsProvider,
  type InjectableUiRuntime,
  useConversationsCtx,
} from '@/lib/conversations-context'
import {
  bringBack,
  endFullPane,
  expandPane,
  fillWithOpened,
  noteClosing,
  showAllPanes,
  toggleFullPane,
  useFullPane,
} from '@/lib/full-pane'
import { registerPageCommands } from '@/lib/page-commands'
import { onPaletteOpenRequest } from '@/lib/palette/open-request'
import { type PaneActions, PaneActionsProvider } from '@/lib/pane-actions'
import {
  focusPane,
  paneRoot,
  requestPaneFocus,
  takePaneFocusRequest,
  usePaneFocus,
} from '@/lib/pane-focus'
import { paneTabIds, paneTabsOf } from '@/lib/pane-tabs'
import {
  requestPanelOpen,
  setAskingChat,
  subscribePanelOpen,
  subscribeScreenOpen,
} from '@/lib/panel-context'
import { sessionPartOf } from '@/lib/session-parents'
import { onShortcutsDialogRequest } from '@/lib/shortcuts-request'
import { loadEdgeAddDiscovered, saveEdgeAddDiscovered } from '@/lib/storage'
import { createTabOrNotice } from '@/lib/tab-limit'
import { trackScreens } from '@/lib/telemetry'
import { shortcutUndo } from '@/lib/undo-offers'
import { cn } from '@/lib/utils'
import {
  clearTabDirty,
  dirtyReasonsForPane,
  dirtyReasonsForTab,
  pruneDirty,
  setPaneDirty,
  useDirtyEntries,
} from '@/lib/workspace-guards'
import {
  loadMobilePanelIndexes,
  persistMobilePanelIndexes,
} from '@/lib/workspace-mobile'
import {
  CHAT_SCREEN,
  chatSessionScreen,
  deepLinkScreen,
  extPageIdForScreen,
  isChatScreen,
  MAX_COLUMNS,
  minColumnFraction,
  type ScreenPlacement,
  screenLabel,
  screensForChat,
  sessionIdForChatScreen,
  swappedPlacement,
  type TabScreen,
  tabColumns,
  tabPaneIds,
  tabSizes,
  type WorkspaceTab,
  withPaneSplit,
} from '@/lib/workspace-tabs'
import { Configuration } from '@/pages/Configuration'
import { useUnsavedGuard } from '@/pages/Configuration/tabs/WorkersTab/useUnsavedGuard'
import { ExtPage } from '@/pages/Ext'
import { TracesV2 } from '@/pages/TracesV2'
import { Workers } from '@/pages/Workers'
import type { PageCommandsApi, PanelSide } from '@/types/injectable-ui'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

function firstPartyPageTitle(screen: TabScreen): string {
  if (isChatScreen(screen)) return 'Chat'
  if (screen === 'workers') return 'Workers'
  if (screen === 'traces') return 'Traces'
  return screen
}

/** Whether opening `screen` changes a chat `tab` does not show: it waits there. */
function opensOffScreen(
  tab: WorkspaceTab,
  screen: TabScreen,
  placement: ScreenPlacement | undefined,
): boolean {
  const chatId = placement?.forChat
  return (
    chatId !== undefined &&
    !isChatScreen(screen) &&
    !isSharedScreen(screen) &&
    !chatsShownIn(tab).some((chat) => chat.chatId === chatId)
  )
}

/** `placement` with the chat that asks: the open may wait its turn, and
    another chat be on screen by then. */
function askedFrom(
  tab: WorkspaceTab,
  screen: TabScreen,
  placement: ScreenPlacement | undefined,
): ScreenPlacement | undefined {
  if (placement?.forChat || isChatScreen(screen) || isSharedScreen(screen))
    return placement
  const forChat = askingChatIn(tab)
  return forChat ? { ...placement, forChat } : placement
}

/** Focus the pane of the screen the keyboard asked for, if it is open. */
function focusRequestedPane(tab: WorkspaceTab): void {
  const request = takePaneFocusRequest(tab.screens)
  if (request === null) return
  const column = columnForChat(
    tab,
    request.screen,
    request.forChat ?? askingChatIn(tab),
  )
  const paneId = tabPaneIds(tab)[column]
  if (!paneId) return
  const root = paneRoot(paneId)
  // Already inside it (the chat's composer takes the caret as it mounts):
  // moving focus to the pane's root would only take it away again.
  if (!root) return
  const active = document.activeElement
  if (active === root || !root.contains(active)) focusPane(root)
}

/**
 * The `commands` a pane hands its page: registrations are keyed to this pane
 * so their keys fire only while focus is inside it, and every one still
 * registered when the pane unmounts is removed with it.
 */
export function usePaneCommandsApi(
  pageId: string,
  pageTitle: string | undefined,
  paneId: string,
): PageCommandsApi {
  const removersRef = useRef(new Set<() => void>())
  const api = useMemo<PageCommandsApi>(
    () => ({
      register(commands) {
        const off = registerPageCommands({
          pageId,
          pageTitle,
          source: 'page',
          paneId,
          commands,
        })
        const remove = () => {
          removersRef.current.delete(remove)
          off()
        }
        removersRef.current.add(remove)
        return remove
      },
    }),
    [pageId, pageTitle, paneId],
  )
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new api means a new pane identity; what the old one registered goes with it.
  useEffect(
    () => () => {
      for (const remove of [...removersRef.current]) remove()
    },
    [api],
  )
  return api
}

/** The column of the chat a pane stands beside, its own or a sub-agent's; -1 for
 *  a pane every chat shares. */
function chatColumnOf(tab: WorkspaceTab, paneId: string): number {
  const chat = chatOfPanel(tab, paneId)
  return chat ? tabPaneIds(tab).indexOf(chat.paneId) : -1
}

/** Every key unsaved work may be registered under: each pane, and each of
 *  its tabs (`lib/pane-tabs.ts`). */
function paneIdsByTab(tabs: WorkspaceTab[]): Map<string, Set<string>> {
  return new Map(
    tabs.map((tab) => [
      tab.id,
      new Set([...tabPaneIds(tab), ...paneTabIds(tab)]),
    ]),
  )
}

interface WorkspacePanelCommands {
  openScreen: (screen: TabScreen, placement?: ScreenPlacement) => void
  split: (side: 'left' | 'right', beside?: SplitTarget) => void
}

/** The pane of `tab` that holds focus, if any. */
function focusedPaneId(tab: WorkspaceTab): string | null {
  const active = document.activeElement
  if (!active) return null
  return (
    tabPaneIds(tab).find((paneId) => paneRoot(paneId)?.contains(active)) ?? null
  )
}

export function App({
  injectableUiRuntime,
}: {
  injectableUiRuntime?: Promise<InjectableUiRuntime>
}) {
  // The preference (light / dark / system) is what the switch and settings
  // edit; the resolved theme is what surfaces that only know two render in.
  const [themePreference, setThemePreference] = useThemePreference()
  const [theme] = useTheme()
  useEffect(() => armCompletionBell(), [])
  const { setDirty: setSettingsDirty, tryNavigate: trySettingsNavigation } =
    useUnsavedGuard({ guardHashNavigation: true })
  const [view] = useHashRoute()
  const narrowSettings = useMediaQuery('(max-width: 639px)')
  const [shortcutsOpen, setShortcutsOpen] = useState(false)
  // The sidebar's help button and any worker page open the same dialog.
  useEffect(() => onShortcutsDialogRequest(() => setShortcutsOpen(true)), [])
  // Held here, not in `PaletteHost`: ⌘K is one way in and the phone header's
  // search affordance is the other, so the state has to sit above both.
  const [paletteOpen, setPaletteOpen] = useState(false)
  const [paletteQuery, setPaletteQuery] = useState('')
  useEffect(
    () =>
      onPaletteOpenRequest((request) => {
        setPaletteQuery(request.query ?? '')
        setPaletteOpen(true)
      }),
    [],
  )
  const tabLimit = useTabLimit()
  const panelsFollowChat = usePanelsFollowChat()
  const workspace = useWorkspaceTabs({
    tabLimit,
    isSharedScreen,
    panelsFollowChat,
  })
  const { activeTabId, layoutSource } = workspace
  // One report per change of what the active workspace shows: switching tabs
  // or changing a panel's screen.
  // The tab id is in the key so a switch between two tabs that show the same
  // screens still reports.
  const activeScreens = JSON.stringify([
    activeTabId,
    workspace.activeTab.screens,
  ])
  // The local layout shows before the server one replaces it: report only
  // the hydrated layout.
  useEffect(() => {
    if (layoutSource === 'pending') return
    trackScreens(JSON.parse(activeScreens)[1])
  }, [activeScreens, layoutSource])
  const workspaceRef = useRef(workspace)
  workspaceRef.current = workspace
  useEffect(
    () => setAskingChat(() => askingChatIn(workspaceRef.current.activeTab)),
    [],
  )
  // Per-workspace phone panel, derived so a tab switch renders its own panel first.
  const [mobilePanelIndexes, setMobilePanelIndexes] = useState(
    loadMobilePanelIndexes,
  )
  const mobilePanelIndex = mobilePanelIndexes[activeTabId] ?? 0
  const setMobilePanelIndex = useCallback((index: number) => {
    const tabId = workspaceRef.current.activeTabId
    setMobilePanelIndexes((current) => {
      if (current[tabId] === index) return current
      const next = { ...current, [tabId]: index }
      persistMobilePanelIndexes(next)
      return next
    })
  }, [])
  const layoutSignature = JSON.stringify([
    workspace.chatPaneIds,
    workspace.tabs.map((tab) => [tab.id, tabPaneIds(tab), paneTabIds(tab)]),
  ])
  // biome-ignore lint/correctness/useExhaustiveDependencies: the layout signature is the trigger, not a value read here.
  useEffect(() => {
    const live = new Set(workspaceRef.current.tabs.map((tab) => tab.id))
    const { tabs, chatPaneIds } = workspaceRef.current
    pruneDirty(live, paneIdsByTab(tabs), new Set(chatPaneIds))
    // The temporary layout may not contain the workspace being restored.
    if (layoutSource === 'pending') return
    setMobilePanelIndexes((current) => {
      const kept = Object.fromEntries(
        Object.entries(current).filter(([id]) => live.has(id)),
      )
      if (Object.keys(kept).length === Object.keys(current).length)
        return current
      persistMobilePanelIndexes(kept)
      return kept
    })
  }, [layoutSignature, layoutSource])

  // Unsaved work: the console's own dialog on close; the native prompt only for reload.
  const dirtyEntries = useDirtyEntries()
  const [discardPrompt, setDiscardPrompt] = useState<{
    title: string
    proceed: () => void
  } | null>(null)
  const discardPromptRef = useRef(discardPrompt)
  discardPromptRef.current = discardPrompt
  useEffect(() => {
    if (dirtyEntries.length === 0) return
    const onBeforeUnload = (event: BeforeUnloadEvent) => {
      event.preventDefault()
      event.returnValue = ''
      return ''
    }
    window.addEventListener('beforeunload', onBeforeUnload)
    return () => window.removeEventListener('beforeunload', onBeforeUnload)
  }, [dirtyEntries.length])
  const requestCloseTab = useCallback((id: string) => {
    if (discardPromptRef.current) return
    if (workspaceRef.current.tabs.length <= 1) return
    // Its chats keep their own panels, and the unsaved work in them.
    const chatPanes = new Set(workspaceRef.current.chatPaneIds)
    const reasons = dirtyReasonsForTab(id, chatPanes)
    const proceed = () => {
      clearTabDirty(id, chatPanes)
      workspaceRef.current.closeTab(id)
    }
    if (reasons.length === 0) {
      proceed()
      return
    }
    setDiscardPrompt({
      title: 'Close this workspace?',
      proceed,
    })
  }, [])
  const requestClosePanes = useCallback(
    (tabId: string, paneIds: readonly string[], close: () => void) => {
      if (discardPromptRef.current) return
      // A pane's unsaved work is that of the tabs it shows. A sub-agent's
      // panel may hold another under the pane's own id, which stays.
      const tab = workspaceRef.current.tabs.find((entry) => entry.id === tabId)
      const keys = paneIds.flatMap((paneId) =>
        tab ? paneTabsOf(tab, paneId).map((entry) => entry.id) : [paneId],
      )
      const reasons = [...new Set(keys)].flatMap((key) =>
        dirtyReasonsForPane(key),
      )
      const proceed = () => {
        for (const key of keys) setPaneDirty(tabId, key, false)
        close()
      }
      if (reasons.length === 0) {
        proceed()
        return
      }
      setDiscardPrompt({
        title:
          paneIds.length === 1
            ? 'Close this panel?'
            : `Close ${paneIds.length} panels?`,
        proceed,
      })
    },
    [],
  )
  /** Close one of a pane's tabs, asking first when it holds unsaved work. */
  const requestClosePaneTab = useCallback(
    (tabId: string, paneTabId: string, close: () => void) => {
      if (discardPromptRef.current) return
      const proceed = () => {
        setPaneDirty(tabId, paneTabId, false)
        close()
      }
      if (dirtyReasonsForPane(paneTabId).length === 0) {
        proceed()
        return
      }
      setDiscardPrompt({ title: 'Close this tab?', proceed })
    },
    [],
  )

  const decisionCaller = useRef<{ tabId: string; paneId: string } | null>(null)
  const panelCommandsRef = useRef<WorkspacePanelCommands | null>(null)
  const openWorkspaceScreen = useCallback(
    (screen: TabScreen, placement?: ScreenPlacement) => {
      // The keyboard asked for this screen, so the keyboard lands in it: the
      // panes consume the request once the screen has a pane.
      // A page for a chat that is not on screen takes nothing.
      if (!opensOffScreen(workspaceRef.current.activeTab, screen, placement))
        requestPaneFocus(screen, placement?.forChat)
      const commands = panelCommandsRef.current
      if (commands) commands.openScreen(screen, placement)
      else workspaceRef.current.openScreen(screen, placement)
      window.requestAnimationFrame(() =>
        focusRequestedPane(workspaceRef.current.activeTab),
      )
    },
    [],
  )
  useEffect(
    () =>
      registerDecisionChatWorkspace({
        caller(screen) {
          const tab = workspaceRef.current.activeTab
          const index = screen ? tab.screens.indexOf(screen) : -1
          const last = decisionCaller.current
          const paneId =
            (last?.tabId === tab.id && tabPaneIds(tab).includes(last.paneId)
              ? last.paneId
              : undefined) ??
            focusedPaneId(tab) ??
            (index >= 0 ? tabPaneIds(tab)[index] : undefined)
          if (!paneId)
            throw new Error('The calling workspace pane is unavailable.')
          return { tabId: tab.id, paneId }
        },
        open(id, caller) {
          const current = workspaceRef.current
          const tab = current.tabs.find((tab) => tab.id === caller.tabId)
          if (!tab || !tabPaneIds(tab).includes(caller.paneId)) return
          const screen = chatSessionScreen(id)
          requestPaneFocus(screen)
          if (tab.screens.includes(screen)) {
            if (tab.id === current.activeTabId) openWorkspaceScreen(screen)
            return
          }
          if (tabColumns(tab) >= MAX_COLUMNS)
            throw new Error('This workspace has no room for another panel.')
          const beside = { paneId: caller.paneId, screen }
          const commands = panelCommandsRef.current
          if (commands && tab.id === current.activeTabId)
            commands.split('right', beside)
          else current.addColumn(tab.id, 'right', beside)
        },
        close(id) {
          const current = workspaceRef.current
          const screen = chatSessionScreen(id)
          for (const tab of current.tabs) {
            const column = tab.screens.indexOf(screen)
            if (column < 0) continue
            if (tabColumns(tab) === 1) current.detachScreen(tab.id, column)
            else current.removeColumn(tab.id, tabPaneIds(tab)[column])
          }
        },
      }),
    [openWorkspaceScreen],
  )
  const stepPaneFocus = useCallback((delta: 1 | -1) => {
    const roots = tabPaneIds(workspaceRef.current.activeTab)
      .map(paneRoot)
      .filter((root): root is HTMLElement => root !== null)
    if (roots.length === 0) return
    const current = roots.findIndex((root) =>
      root.contains(document.activeElement),
    )
    const start = delta === 1 ? 0 : roots.length - 1
    const next =
      current === -1 ? start : (current + delta + roots.length) % roots.length
    focusPane(roots[next])
  }, [])
  // The keys split the pane you are in, the way an editor splits the group
  // it is in; with focus outside every pane, the tab grows at that edge.
  const splitWorkspacePanel = useCallback((side: 'left' | 'right') => {
    const current = workspaceRef.current
    const paneId = focusedPaneId(current.activeTab)
    const beside = paneId ? { paneId } : undefined
    const commands = panelCommandsRef.current
    if (commands) commands.split(side, beside)
    else current.addColumn(current.activeTab.id, side, beside)
  }, [])
  // The pane in use fills the tab; the same key brings the others back.
  // Where only the chat is left, it opens the page closed last instead.
  const toggleFull = useCallback(() => {
    const { activeTab } = workspaceRef.current
    const ids = tabPaneIds(activeTab)
    const used = [focusedPaneId(activeTab), decisionCaller.current?.paneId]
    toggleFullPane(
      activeTab,
      used.find((id) => !!id && ids.includes(id)) ?? undefined,
      (screen) => {
        // Beside this chat, whatever other workspace tab shows the page, too.
        if (screen) requestPaneFocus(screen)
        const beside = {
          paneId: ids[0],
          screen,
          forChat: askingChatIn(activeTab),
        }
        const commands = panelCommandsRef.current
        if (commands) commands.split('right', beside)
        else workspaceRef.current.addColumn(activeTab.id, 'right', beside)
      },
    )
  }, [])
  useEffect(
    () =>
      subscribePanelOpen((event) => {
        openWorkspaceScreen(`ext:${event.pageId}`, {
          forChat: event.conversationId ?? undefined,
        })
      }),
    [openWorkspaceScreen],
  )
  // A worker page placing any screen from this browser (`host.panels.
  // openScreen`): the same placement as the palette's, in the tab on screen.
  useEffect(
    () =>
      subscribeScreenOpen(
        ({
          screen,
          relativeTo,
          direction,
          sizes,
          replaces,
          reuseBeside,
          draft,
        }) => {
          const placement = {
            relativeTo,
            direction,
            sizes,
            replaces,
            reuseBeside,
            draft,
          }
          const open = () => openWorkspaceScreen(screen, placement)
          // A screen that takes another column's place asks first when that panel has unsaved work, the way
          // closing it does.
          const tab = workspaceRef.current.activeTab
          const swap = swappedPlacement(tab, screen, placement)
          if (swap && dirtyReasonsForPane(swap.replacedPaneId).length > 0) {
            if (discardPromptRef.current) return
            setDiscardPrompt({
              title: 'Replace this panel?',
              proceed: () => {
                setPaneDirty(tab.id, swap.replacedPaneId, false)
                open()
              },
            })
            return
          }
          open()
        },
      ),
    [openWorkspaceScreen],
  )
  // Closing settings only drops the `#/configuration` hash: the hash never
  // named the active tab, so the workspace stays exactly where it was.
  const closeSettings = useCallback(() => {
    window.location.replace('#/')
  }, [])
  const requestCloseSettings = useCallback(() => {
    trySettingsNavigation(closeSettings)
  }, [closeSettings, trySettingsNavigation])
  const openSettings = useCallback(() => {
    const targetHash = hashForSettingsLanding(narrowSettings)
    if (window.location.hash !== targetHash) window.location.hash = targetHash
  }, [narrowSettings])
  const toggleSettings = useCallback(() => {
    if (view === 'configuration') requestCloseSettings()
    else openSettings()
  }, [view, openSettings, requestCloseSettings])
  // ── Deep links ──
  // `#/workers` (and `#/chat` / `#/traces-v2`, legacy aliases of traces) are
  // one-shot commands, never state: open the screen with the same placement
  // as an agent's ade::workspace::open and a worker's panel-open (reuse
  // the tab showing it, else beside chat, else a fresh tab), then drop the
  // hash so a reload trusts the workspace store — the active tab — instead
  // of replaying the link. Waits for the layout to hydrate so the link lands
  // on the real tabs, not the local copy. `#/traces` and worker pages have
  // no deep link here: `#/traces` and `#/worker/<scope>` boot the standalone
  // shell instead (main.tsx).
  useEffect(() => {
    if (layoutSource === 'pending') return
    const consume = () => {
      const screen = deepLinkScreen(window.location.hash)
      if (screen === null) return
      replaceHash('#/')
      // The page it names may be open behind an expanded one.
      showAllPanes()
      workspaceRef.current.openScreen(screen)
    }
    consume()
    window.addEventListener('hashchange', consume)
    return () => window.removeEventListener('hashchange', consume)
  }, [layoutSource])

  const paletteWorkspace = useMemo(
    (): PaletteWorkspace => ({
      tabs: workspace.tabs,
      activeTabId: workspace.activeTabId,
      activate: (id) => workspaceRef.current.activateTab(id),
      canCreate: workspace.canCreateTab,
      create: () => workspaceRef.current.createTab({ columns: 1 }),
      close: requestCloseTab,
      step: (delta) => workspaceRef.current.activateAdjacent(delta),
      split: splitWorkspacePanel,
      toggleFullPane: toggleFull,
      focusPane: stepPaneFocus,
    }),
    [
      workspace.tabs,
      workspace.activeTabId,
      workspace.canCreateTab,
      requestCloseTab,
      splitWorkspacePanel,
      stepPaneFocus,
      toggleFull,
    ],
  )

  /* Every global shortcut the console has, dispatched from the registry.
 Which keys reach here while the caret is in a field, and which stand
 down, is the registry's call — not this component's. */
  useKeybindings({
    'palette.toggle': () => {
      setPaletteQuery('')
      setPaletteOpen((current) => !current)
    },
    'app.settings': toggleSettings,
    'app.shortcuts': () => setShortcutsOpen((current) => !current),
    // Both open the chat pane first: the dialogs live in it.
    'chat.new': () => {
      openWorkspaceScreen(CHAT_SCREEN)
      requestChatDialog('new-chat')
    },
    // Read at the keystroke: without an offer the key stays the browser's.
    get 'chat.undo'() {
      return shortcutUndo(document.activeElement)
    },
    'project.add': () => {
      openWorkspaceScreen(CHAT_SCREEN)
      requestChatDialog('add-project')
    },
    'page.chat': () => openWorkspaceScreen(CHAT_SCREEN),
    'page.workers': () => openWorkspaceScreen('workers'),
    'page.traces': () => openWorkspaceScreen('traces'),
    // At the limit ⌃T says so instead of doing nothing.
    'workspace.create': () => createTabOrNotice(workspaceRef.current),
    'workspace.next': () => workspaceRef.current.activateAdjacent(1),
    'workspace.previous': () => workspaceRef.current.activateAdjacent(-1),
    'workspace.close': () => requestCloseTab(workspaceRef.current.activeTabId),
    'panel.split': () => splitWorkspacePanel('right'),
    'panel.splitLeft': () => splitWorkspacePanel('left'),
    'panel.next': () => stepPaneFocus(1),
    'panel.previous': () => stepPaneFocus(-1),
    // A dialog keeps the panels behind it as they are.
    'panel.full': () => {
      if (!insideDialog(document.activeElement)) toggleFull()
    },
    // Out of range is a no-op rather than a wrap: pressing 7 with four
    // workspaces open should do nothing, not land somewhere surprising.
    'workspace.selectByIndex': (index) => {
      const tab = workspaceRef.current.tabs[index]
      if (tab) workspaceRef.current.activateTab(tab.id)
    },
  })

  return (
    <ConversationsProvider
      injectableUiRuntime={injectableUiRuntime}
      onConversationRequested={() => {
        openWorkspaceScreen(CHAT_SCREEN)
      }}
      onConversationPanelRequested={(conversationId) => {
        openWorkspaceScreen(chatSessionScreen(conversationId))
      }}
    >
      <Sheet>
        <WorkspaceHeader
          workspace={workspace}
          mobilePanelIndex={mobilePanelIndex}
          onMobilePanelIndexChange={setMobilePanelIndex}
          onCloseTab={requestCloseTab}
          settingsOpen={view === 'configuration'}
          onToggleSettings={toggleSettings}
          onOpenPalette={() => {
            setPaletteQuery('')
            setPaletteOpen(true)
          }}
          theme={themePreference}
          onThemeChange={setThemePreference}
        />
        <ConnectionNotice />
        <WorkspacePanes
          workspace={workspace}
          commandsRef={panelCommandsRef}
          mobilePanelIndex={mobilePanelIndex}
          onMobilePanelIndexChange={setMobilePanelIndex}
          onRequestClosePanes={requestClosePanes}
          onRequestClosePaneTab={requestClosePaneTab}
          onPaneInteraction={(paneId) => {
            decisionCaller.current = { tabId: activeTabId, paneId }
            notePaneUsed(workspaceRef.current.activeTab, paneId)
          }}
        />
        <ExtOverlays />
        <EngineDisconnectOverlay />
        <EngineHost />
        <ConfirmDialog
          open={discardPrompt !== null}
          onOpenChange={(open) => {
            if (!open) setDiscardPrompt(null)
          }}
          title={discardPrompt?.title ?? ''}
          description="Unsaved work in it will be lost."
          confirmLabel="Close and discard"
          cancelLabel="Keep working"
          onConfirm={() => discardPrompt?.proceed()}
        />
        {view === 'configuration' ? (
          <ConfigurationOverlay
            hasWorkspace
            theme={themePreference}
            onThemeChange={setThemePreference}
            onDirtyChange={setSettingsDirty}
            tryNavigate={trySettingsNavigation}
            onClose={requestCloseSettings}
          />
        ) : null}
        <ShortcutsDialog open={shortcutsOpen} onOpenChange={setShortcutsOpen} />
        <EmailPrompt />
        <OnboardingWizardHost />
        <PaletteHost
          open={paletteOpen}
          onOpenChange={setPaletteOpen}
          openScreen={openWorkspaceScreen}
          workspace={paletteWorkspace}
          onOpenSettings={openSettings}
          onOpenShortcuts={() => setShortcutsOpen(true)}
          theme={theme}
          onThemeChange={setThemePreference}
          initialQuery={paletteQuery}
        />
      </Sheet>
    </ConversationsProvider>
  )
}

interface WorkspacePanesProps {
  workspace: UseWorkspaceTabsReturn
  commandsRef: MutableRefObject<WorkspacePanelCommands | null>
  mobilePanelIndex: number
  onMobilePanelIndexChange: (index: number) => void
  onPaneInteraction: (paneId: string) => void
  /** Close panes after the dirty-work guard has had its say. */
  onRequestClosePanes: (
    tabId: string,
    paneIds: readonly string[],
    close: () => void,
  ) => void
  /** Close one of a pane's tabs after the dirty-work guard. */
  onRequestClosePaneTab: (
    tabId: string,
    paneTabId: string,
    close: () => void,
  ) => void
}

interface PanelPresence {
  tabId: string
  paneId: string
  direction: PanelMotionDirection
  token: number
  /** The tabs it had when it was closed, and the chat it stood beside. */
  tabIds?: readonly string[]
  beside?: string
}

interface PendingPanelEntry {
  tabId: string
  column: number
  direction: PanelMotionDirection
}

interface PendingPanelRemoval {
  tabId: string
  paneId: string
  tabIds: readonly string[]
  beside?: string
}

interface PanelDragState {
  paneId: string
  overPaneId: string
}

/** Whether a panel still stands where somebody closed it. With another chat in
    the pane it's that chat's own panel by now, or gone from the screen: then it
    is only closed beside the chat it was closed at. */
function standsWhereClosed(
  tab: WorkspaceTab | undefined,
  { paneId, beside }: { paneId: string; beside?: string },
): tab is WorkspaceTab {
  return (
    tab !== undefined &&
    tabPaneIds(tab).includes(paneId) &&
    chatOfPanel(tab, paneId)?.chatId === beside
  )
}

const DESKTOP_PANEL_MOTION_QUERY = '(min-width: 640px)'
/** Conservative safety net if CSS animation events are interrupted. */
const PANEL_MOTION_FALLBACK_MS = 400

/**
 * The active tab's columns, each a floating panel over the canvas. An
 * unattached column renders the attach affordance instead of a page.
 * Rendered under `ConversationsProvider` (the screen options need it).
 *
 * Columns are proportioned by the tab's stored `sizes` fractions; the
 * 6px gap between panes is a drag handle (live-resized locally, persisted
 * on release). The container's edge slivers grow the split — hover (or
 * tap) one to reveal the add-panel affordance.
 */
export function WorkspacePanes({
  workspace,
  commandsRef,
  mobilePanelIndex,
  onMobilePanelIndexChange,
  onRequestClosePanes,
  onRequestClosePaneTab,
  onPaneInteraction,
}: WorkspacePanesProps) {
  const { screenOptions, extPageTitles } = useScreenOptions()
  const { activeTab } = workspace
  const columns = tabColumns(activeTab)
  const containerRef = useRef<HTMLElement>(null)
  useEffect(() => {
    const frame = window.requestAnimationFrame(() =>
      focusRequestedPane(activeTab),
    )
    return () => window.cancelAnimationFrame(frame)
  }, [activeTab])
  // Match Tailwind's sm breakpoint even with a custom browser font size.
  const singleColumn = useMediaQuery(SINGLE_PANEL_QUERY)
  const desktopPanelMotion = useMediaQuery(DESKTOP_PANEL_MOTION_QUERY)
  const reducedMotion = useMediaQuery(REDUCED_MOTION_QUERY)
  const paneIds = useMemo(() => tabPaneIds(activeTab), [activeTab])
  const layoutSignature = JSON.stringify([activeTab.id, ...paneIds])
  // Which arrangement is on screen: this tab with these chats. Showing another
  // chat brings its panels at once, it does not open them one by one.
  const arrangement = JSON.stringify([
    activeTab.id,
    chatsShownIn(activeTab).map((chat) => chat.chatId),
  ])
  const expanded = useFullPane(activeTab)
  // Before the browser paints: the pane never shows at half the width first.
  useLayoutEffect(() => {
    fillWithOpened(activeTab)
    endFullPane(activeTab)
  }, [activeTab])
  // A phone shows one pane at a time anyway.
  const fullPane = singleColumn ? null : expanded
  const shownMobilePanel = Math.max(0, Math.min(columns - 1, mobilePanelIndex))
  usePaneFocus(
    workspace.layoutSource === 'pending' ? null : paneIds[shownMobilePanel],
    JSON.stringify([activeTab.id, paneIds, activeTab.screens]),
  )
  const workspaceSignature = useMemo(
    () => JSON.stringify([workspace.activeTabId, workspace.tabs]),
    [workspace.activeTabId, workspace.tabs],
  )
  const workspaceSignatureRef = useRef(workspaceSignature)
  workspaceSignatureRef.current = workspaceSignature

  const workspaceRef = useRef(workspace)
  workspaceRef.current = workspace
  const pendingPanelEntryRef = useRef<PendingPanelEntry | undefined>(undefined)
  const previousPanelLayoutRef = useRef({
    arrangement,
    paneIds,
    signature: layoutSignature,
  })
  const panelMotionTokenRef = useRef(0)
  const panelEntryCommandAckRef = useRef(false)
  const queuedPanelCommandsRef = useRef<PendingPanelCommand[]>([])
  const panelCommandInFlightRef = useRef<string | null>(null)
  const dispatchPanelCommandRef = useRef<
    ((command: PendingPanelCommand) => void) | null
  >(null)
  const pendingPanelRemovalsRef = useRef<PendingPanelRemoval[]>([])
  const [panelCommandRevision, setPanelCommandRevision] = useState(0)
  const [panelWritePending, setPanelWritePending] = useState(false)
  const [enteringPanel, setEnteringPanel] = useState<PanelPresence | null>(null)
  const [exitingPanel, setExitingPanel] = useState<PanelPresence | null>(null)
  const exitingPanelRef = useRef<PanelPresence | null>(null)

  const setPanelCommandInFlight = useCallback((signature: string | null) => {
    if (panelCommandInFlightRef.current === signature) return
    panelCommandInFlightRef.current = signature
    setPanelWritePending(signature !== null)
    setPanelCommandRevision((revision) => revision + 1)
  }, [])

  // Reconcile only after React commits. A layout effect can mark the new
  // pane before paint, while an interrupted concurrent render cannot consume
  // the pending intent or advance the previous-layout snapshot.
  useLayoutEffect(() => {
    const commandWorkspaceArrived =
      panelCommandInFlightRef.current !== null &&
      panelCommandInFlightRef.current !== workspaceSignature
    const exiting = exitingPanelRef.current
    if (
      exiting?.tabId === activeTab.id &&
      !standsWhereClosed(activeTab, exiting)
    ) {
      exitingPanelRef.current = null
      setExitingPanel(null)
      workspaceRef.current.closeChatPane(
        exiting.paneId,
        exiting.tabIds,
        exiting.beside,
      )
    }
    const previousLayout = previousPanelLayoutRef.current
    if (previousLayout.signature === layoutSignature) {
      previousLayout.arrangement = arrangement
      if (commandWorkspaceArrived) setPanelCommandInFlight(null)
      if (reducedMotion) setEnteringPanel(null)
      return
    }

    const pendingEntry = pendingPanelEntryRef.current
    const addedWithinActiveTab =
      previousLayout.arrangement === arrangement &&
      paneIds.length === previousLayout.paneIds.length + 1
    const addedPaneIds = addedWithinActiveTab
      ? paneIds.filter((paneId) => !previousLayout.paneIds.includes(paneId))
      : []
    const addedPaneId = addedPaneIds.length === 1 ? addedPaneIds[0] : undefined
    const column = addedPaneId ? paneIds.indexOf(addedPaneId) : -1

    const nextEntry: PanelPresence | null =
      addedPaneId && !reducedMotion && !exitingPanelRef.current
        ? {
            tabId: activeTab.id,
            paneId: addedPaneId,
            direction:
              pendingEntry?.tabId === activeTab.id &&
              pendingEntry.column === column
                ? pendingEntry.direction
                : panelMotionDirection(column, columns),
            token: ++panelMotionTokenRef.current,
          }
        : null
    setEnteringPanel(nextEntry)
    if (commandWorkspaceArrived) {
      if (nextEntry) panelEntryCommandAckRef.current = true
      else setPanelCommandInFlight(null)
    }
    pendingPanelEntryRef.current = undefined
    previousPanelLayoutRef.current = {
      arrangement,
      paneIds,
      signature: layoutSignature,
    }
  }, [
    activeTab,
    arrangement,
    columns,
    layoutSignature,
    paneIds,
    reducedMotion,
    setPanelCommandInFlight,
    workspaceSignature,
  ])

  useLayoutEffect(() => {
    if (!enteringPanel || !panelEntryCommandAckRef.current) return
    panelEntryCommandAckRef.current = false
    setPanelCommandInFlight(null)
  }, [enteringPanel, setPanelCommandInFlight])

  const clearPanelEntry = useCallback((token: number) => {
    setEnteringPanel((current) => (current?.token === token ? null : current))
  }, [])

  const enteringPanelToken = enteringPanel?.token
  useEffect(() => {
    if (enteringPanelToken === undefined) return
    if (reducedMotion) {
      clearPanelEntry(enteringPanelToken)
      return
    }
    const fallback = window.setTimeout(
      () => clearPanelEntry(enteringPanelToken),
      PANEL_MOTION_FALLBACK_MS,
    )
    return () => window.clearTimeout(fallback)
  }, [clearPanelEntry, enteringPanelToken, reducedMotion])

  const pendingMobileColumnRef = useRef<{
    tabId: string
    index: number
    armed: boolean
  } | null>(null)
  const pendingMobileScreenRef = useRef<{
    screen: TabScreen
    forChat?: string
  } | null>(null)

  const focusMobilePanel = useCallback(
    (index: number) => {
      if (window.matchMedia('(min-width: 640px)').matches) return
      onMobilePanelIndexChange(index)
      const container = containerRef.current
      if (container) {
        container.scrollTo({
          left: container.clientWidth * index,
          behavior: 'auto',
        })
      }
    },
    [onMobilePanelIndexChange],
  )

  // A page brought back beside its chat is what the person wants to see now:
  // in front of its pane, on a phone on the screen, and with the focus.
  const broughtBackRef = useRef<{ chatId: string; page: TabScreen } | null>(
    null,
  )
  const closedPages = useMemo(
    () => ({
      ...workspace.closedPages,
      bringBack: (chatId: string, page: TabScreen) => {
        broughtBackRef.current = { chatId, page }
        workspace.closedPages.bringBack(chatId, page)
      },
    }),
    [workspace.closedPages],
  )
  useLayoutEffect(() => {
    if (!broughtBackRef.current) return
    const { chatId, page } = broughtBackRef.current
    for (const [column, paneId] of tabPaneIds(activeTab).entries()) {
      const entry = paneTabsOf(activeTab, paneId).find(
        ({ screen }) => screen === page,
      )
      if (!entry || chatOfPanel(activeTab, paneId)?.chatId !== chatId) continue
      // Focus only works once the page is visible: each step draws again.
      if (activeTab.screens[column] !== page)
        workspaceRef.current.activatePaneTab(activeTab.id, paneId, entry.id)
      else if (!desktopPanelMotion && shownMobilePanel !== column)
        focusMobilePanel(column)
      else {
        broughtBackRef.current = null
        const root = paneRoot(paneId)
        if (root) focusPane(root)
      }
      return
    }
    broughtBackRef.current = null
  }, [activeTab, desktopPanelMotion, focusMobilePanel, shownMobilePanel])

  // First-run discoverability for the edge add zones: nudge until the user
  // adds a panel THROUGH a zone (either side), then remember in localStorage
  // so it never plays again. Deliberately not inferred from existing splits —
  // the default workspace already ships a 2-column tab.
  const [edgeNudge, setEdgeNudge] = useState(() => !loadEdgeAddDiscovered())
  const addEdgeColumn = useCallback(
    (side: 'left' | 'right', mobileIndex?: number) =>
      dispatchPanelCommandRef.current?.({
        type: 'add',
        tabId: activeTab.id,
        side,
        mobileIndex,
      }),
    [activeTab.id],
  )

  const shownPaneRef = useRef({ arrangement: '', paneId: '' })
  // A tab switch restores the panel that tab was last showing. An `open`
  // command takes precedence and reveals its exact target once committed.
  // Keeping both cases in one layout effect prevents the tab restoration
  // from undoing the requested focus before paint.
  useLayoutEffect(() => {
    const container = containerRef.current
    const tabChanged = container?.dataset.activeTab !== activeTab.id
    if (container && tabChanged) {
      pendingMobileColumnRef.current = null
      container.dataset.activeTab = activeTab.id
    }

    const pendingScreen = pendingMobileScreenRef.current
    const pendingIndex = pendingScreen
      ? columnForChat(
          activeTab,
          pendingScreen.screen,
          pendingScreen.forChat ?? askingChatIn(activeTab),
        )
      : -1
    if (pendingIndex >= 0) {
      pendingMobileScreenRef.current = null
      shownPaneRef.current = { arrangement, paneId: paneIds[pendingIndex] }
      focusMobilePanel(pendingIndex)
      return
    }
    // Another chat may have panels on the other side: a phone stays on the pane
    // it shows, wherever that is now.
    const last = shownPaneRef.current
    const kept = tabChanged ? -1 : paneIds.indexOf(last.paneId)
    const moved = last.arrangement !== arrangement
    shownPaneRef.current = {
      arrangement,
      paneId: paneIds[moved && kept >= 0 ? kept : shownMobilePanel],
    }
    if (moved && kept >= 0 && kept !== shownMobilePanel) {
      focusMobilePanel(kept)
      return
    }
    if (container && tabChanged) {
      const index = Math.max(0, Math.min(columns - 1, mobilePanelIndex))
      container.scrollTo({
        left: container.clientWidth * index,
        behavior: 'auto',
      })
    }
  }, [
    activeTab,
    arrangement,
    columns,
    focusMobilePanel,
    mobilePanelIndex,
    paneIds,
    shownMobilePanel,
  ])

  useEffect(() => {
    const pending = pendingMobileColumnRef.current
    if (
      pending?.armed &&
      pending.tabId === activeTab.id &&
      pending.index < columns
    ) {
      pendingMobileColumnRef.current = null
      onMobilePanelIndexChange(pending.index)
      const container = containerRef.current
      if (container) {
        container.scrollTo({
          left: container.clientWidth * pending.index,
          behavior: 'auto',
        })
      }
      return
    }
    if (workspace.layoutSource === 'pending' || mobilePanelIndex < columns)
      return
    const next = Math.max(0, columns - 1)
    onMobilePanelIndexChange(next)
    const container = containerRef.current
    if (container) container.scrollTo({ left: container.clientWidth * next })
  }, [
    activeTab.id,
    columns,
    mobilePanelIndex,
    onMobilePanelIndexChange,
    workspace.layoutSource,
  ])

  // Fractions while a divider drag is live. Committing does NOT clear
  // them: the store notifies through useSyncExternalStore, which doesn't
  // batch with our setState — clearing here would render one frame of
  // the OLD stored sizes (a visible blink) before the write lands. The
  // override instead stays on until the stored sizes catch up, and is
  // dropped in the render below exactly when doing so changes nothing.
  // Keyed so switching tabs or changing the split drops a stale drag
  // instead of applying it to the wrong columns.
  const [dragSizes, setDragSizes] = useState<number[] | null>(null)
  const dragSizesRef = useRef<number[] | null>(null)
  const commitPendingRef = useRef(false)
  const [isResizing, setIsResizing] = useState(false)
  const isResizingRef = useRef(false)
  const [panelDrag, setPanelDrag] = useState<PanelDragState | null>(null)
  const panelDragRef = useRef<PanelDragState | null>(null)
  const clearPanelDrag = useCallback(() => {
    panelDragRef.current = null
    setPanelDrag(null)
  }, [])
  const startPanelDrag = useCallback(
    (paneId: string, event: ReactDragEvent<HTMLButtonElement>) => {
      const next = { paneId, overPaneId: paneId }
      panelDragRef.current = next
      setPanelDrag(next)
      event.dataTransfer.effectAllowed = 'move'
      event.dataTransfer.setData('text/plain', paneId)

      const panel = paneRoot(paneId)
      if (!panel) return
      const rect = panel.getBoundingClientRect()
      event.dataTransfer.setDragImage(
        panel,
        Math.max(0, Math.min(rect.width, event.clientX - rect.left)),
        Math.max(0, Math.min(rect.height, event.clientY - rect.top)),
      )
    },
    [],
  )
  const targetPanelDrag = useCallback((paneId: string) => {
    const current = panelDragRef.current
    if (!current || current.overPaneId === paneId) return
    const next = { ...current, overPaneId: paneId }
    panelDragRef.current = next
    setPanelDrag(next)
  }, [])
  const startResize = useCallback(() => {
    isResizingRef.current = true
    setIsResizing(true)
  }, [])
  const endResize = useCallback(() => {
    isResizingRef.current = false
    setIsResizing(false)
  }, [])
  useEffect(() => {
    void activeTab.id
    clearPanelDrag()
    isResizingRef.current = false
    setIsResizing(false)
  }, [activeTab.id, clearPanelDrag])
  const sizesKey = `${arrangement}:${columns}`
  const prevSizesKeyRef = useRef(sizesKey)
  if (prevSizesKeyRef.current !== sizesKey) {
    prevSizesKeyRef.current = sizesKey
    dragSizesRef.current = null
    commitPendingRef.current = false
    if (dragSizes !== null) setDragSizes(null)
  }

  const storedSizes = tabSizes(activeTab)
  if (
    dragSizes !== null &&
    commitPendingRef.current &&
    dragSizes.length === storedSizes.length &&
    dragSizes.every((s, i) => Math.abs(s - storedSizes[i]) < 0.001)
  ) {
    // The store caught up with the committed drag — retire the override
    // while it's a visual no-op (guarded render-phase state update).
    commitPendingRef.current = false
    dragSizesRef.current = null
    setDragSizes(null)
  }
  const sizes = dragSizes ?? storedSizes

  const resizePair = (index: number, delta: number) => {
    if (enteringPanel || exitingPanelRef.current) return
    const current = dragSizesRef.current ?? tabSizes(activeTab)
    // A pair that is narrower than that already shares what it has.
    const minFraction = Math.min(
      minColumnFraction(columns),
      (current[index] + current[index + 1]) / 4,
    )
    const bounded = Math.max(
      -(current[index] - minFraction),
      Math.min(current[index + 1] - minFraction, delta),
    )
    if (bounded === 0) return
    const next = [...current]
    next[index] += bounded
    next[index + 1] -= bounded
    commitPendingRef.current = false
    dragSizesRef.current = next
    setDragSizes(next)
  }

  const commitResize = () => {
    if (enteringPanel || exitingPanelRef.current) return
    const next = dragSizesRef.current
    if (!next) return
    if (
      next.length === storedSizes.length &&
      next.every((size, index) => Math.abs(size - storedSizes[index]) < 0.001)
    ) {
      commitPendingRef.current = false
      dragSizesRef.current = null
      setDragSizes(null)
      return
    }
    commitPendingRef.current = true
    setPanelCommandInFlight(workspaceSignatureRef.current)
    workspace.resizeColumns(activeTab.id, next)
  }

  const finalizePanelExit = useCallback(
    (token: number) => {
      const exiting = exitingPanelRef.current
      if (!exiting || exiting.token !== token) return

      exitingPanelRef.current = null
      const current = workspaceRef.current
      const target = current.tabs.find((tab) => tab.id === exiting.tabId)
      if (!standsWhereClosed(target, exiting))
        // Nothing changes on screen, so nothing waits for it.
        current.closeChatPane(exiting.paneId, exiting.tabIds, exiting.beside)
      else if (tabColumns(target) > 1) {
        setPanelCommandInFlight(workspaceSignatureRef.current)
        current.removeColumn(exiting.tabId, exiting.paneId)
      }
      setExitingPanel(null)
    },
    [setPanelCommandInFlight],
  )

  const tabIdsOf = useCallback(
    (paneId: string) =>
      paneTabsOf(workspaceRef.current.activeTab, paneId).map(({ id }) => id),
    [],
  )
  const requestPanelRemoval = useCallback(
    (column: number) => {
      if (columns <= 1 || column < 0 || column >= columns) return
      const paneId = paneIds[column]
      if (!paneId) return

      // Presence motion and optimistic workspace writes are serialized. A
      // second close is queued by pane identity instead of being discarded.
      if (
        enteringPanel ||
        exitingPanelRef.current ||
        panelCommandInFlightRef.current !== null ||
        isResizingRef.current ||
        panelDragRef.current !== null
      ) {
        const alreadyQueued = pendingPanelRemovalsRef.current.some(
          (pending) =>
            pending.tabId === activeTab.id && pending.paneId === paneId,
        )
        if (!alreadyQueued) {
          pendingPanelRemovalsRef.current.push({
            tabId: activeTab.id,
            paneId,
            tabIds: tabIdsOf(paneId),
            beside: chatOfPanel(workspaceRef.current.activeTab, paneId)?.chatId,
          })
        }
        return
      }

      const panel = containerRef.current?.querySelector<HTMLElement>(
        `[data-workspace-panel="${column}"]`,
      )
      if (panel?.contains(document.activeElement)) {
        // A chat's own page gives the keyboard back to its chat.
        const chatColumn = chatColumnOf(activeTab, paneId)
        const neighborColumn =
          chatColumn >= 0
            ? chatColumn
            : column < columns - 1
              ? column + 1
              : column - 1
        const neighbor = containerRef.current?.querySelector<HTMLElement>(
          `[data-workspace-panel="${neighborColumn}"]`,
        )
        if (neighbor) bringBack(neighbor)
        neighbor?.focus({ preventScroll: true })
      }
      showAllPanes()
      noteClosing(activeTab, paneId)

      if (reducedMotion) {
        setPanelCommandInFlight(workspaceSignatureRef.current)
        workspaceRef.current.removeColumn(activeTab.id, paneId)
        return
      }

      const nextExit: PanelPresence = {
        tabId: activeTab.id,
        paneId,
        direction: panelMotionDirection(column, columns),
        token: ++panelMotionTokenRef.current,
        tabIds: tabIdsOf(paneId),
        beside: chatOfPanel(workspaceRef.current.activeTab, paneId)?.chatId,
      }
      exitingPanelRef.current = nextExit
      setExitingPanel(nextExit)
    },
    [
      activeTab,
      columns,
      enteringPanel,
      paneIds,
      reducedMotion,
      setPanelCommandInFlight,
      tabIdsOf,
    ],
  )

  useEffect(() => {
    // Background-tab writes can leave the active pane ids unchanged.
    void workspaceSignature
    if (
      enteringPanel ||
      exitingPanelRef.current ||
      panelCommandInFlightRef.current !== null ||
      isResizing ||
      panelDrag !== null
    )
      return
    while (pendingPanelRemovalsRef.current.length > 0) {
      const pending = pendingPanelRemovalsRef.current.shift()
      if (!pending) return

      const here = pending.tabId === activeTab.id
      const target = here
        ? activeTab
        : workspaceRef.current.tabs.find(({ id }) => id === pending.tabId)
      if (!standsWhereClosed(target, pending)) {
        workspaceRef.current.closeChatPane(
          pending.paneId,
          pending.tabIds,
          pending.beside,
        )
        continue
      }
      if (tabColumns(target) <= 1) continue
      if (here) requestPanelRemoval(tabPaneIds(target).indexOf(pending.paneId))
      else {
        setPanelCommandInFlight(workspaceSignatureRef.current)
        workspaceRef.current.removeColumn(pending.tabId, pending.paneId)
      }
      return
    }
  }, [
    activeTab,
    enteringPanel,
    isResizing,
    panelDrag,
    requestPanelRemoval,
    setPanelCommandInFlight,
    workspaceSignature,
  ])

  const exitingPanelToken = exitingPanel?.token
  useEffect(() => {
    if (exitingPanelToken === undefined) return
    if (reducedMotion || exitingPanel?.tabId !== activeTab.id) {
      finalizePanelExit(exitingPanelToken)
      return
    }
    const fallback = window.setTimeout(
      () => finalizePanelExit(exitingPanelToken),
      PANEL_MOTION_FALLBACK_MS,
    )
    return () => window.clearTimeout(fallback)
  }, [
    activeTab.id,
    exitingPanel,
    exitingPanelToken,
    finalizePanelExit,
    reducedMotion,
  ])

  const enteringColumn = enteringPanel
    ? paneIds.indexOf(enteringPanel.paneId)
    : -1
  const exitingColumn =
    exitingPanel?.tabId === activeTab.id
      ? paneIds.indexOf(exitingPanel.paneId)
      : -1
  const enteringDivider =
    enteringColumn >= 0 ? dividerForPanel(enteringColumn, columns) : null
  const exitingDivider =
    exitingColumn >= 0 ? dividerForPanel(exitingColumn, columns) : null
  const panelMotionActive = enteringPanel !== null || exitingPanel !== null
  const panelMotionActiveRef = useRef(panelMotionActive)
  panelMotionActiveRef.current = panelMotionActive

  const executePanelCommand = useCallback(
    (command: PendingPanelCommand): boolean => {
      const current = workspaceRef.current
      if (command.type === 'open') {
        const { activeTab, panelsFollowChat } = current
        const origin = current.tabs.find((tab) => tab.id === command.tabId)
        if (
          panelsFollowChat &&
          opensOffScreen(origin ?? activeTab, command.screen, command.placement)
        ) {
          // Nothing on screen changes, so there is nothing to wait for: but for
          // a part of a chat on screen, whose page stands beside that one.
          const { screen } = command
          const forChat = command.placement?.forChat
          if (
            forChat &&
            (!origin || origin.id === activeTab.id) &&
            chatBeside(forChat, chatsShownIn(activeTab), sessionPartOf())
          ) {
            const column = columnForChat(activeTab, screen, forChat)
            if (column >= 0) focusMobilePanel(column)
            else pendingMobileScreenRef.current = { screen, forChat }
          }
          current.openScreenInTab(
            (origin ?? activeTab).id,
            command.screen,
            command.placement,
          )
          return false
        }
        if (!origin || origin.id === activeTab.id) {
          const existingColumn = columnForChat(
            activeTab,
            command.screen,
            command.placement?.forChat ?? askingChatIn(activeTab),
          )
          if (existingColumn >= 0) {
            focusMobilePanel(existingColumn)
            return false
          }
          pendingMobileScreenRef.current = {
            screen: command.screen,
            forChat: command.placement?.forChat,
          }
          current.openScreen(command.screen, command.placement)
          return true
        }
        const forChat = command.placement?.forChat ?? askingChatIn(origin)
        if (
          current.tabs.some((tab) =>
            // Without a chat an open reuses whoever's panel shows the page.
            (forChat ? screensForChat(tab, forChat) : tab.screens).includes(
              command.screen,
            ),
          )
        ) {
          return false
        }
        current.openScreenInTab(origin.id, command.screen, command.placement)
        return true
      }

      const side = command.side
      const target = current.tabs.find((tab) => tab.id === command.tabId)
      const beside = command.beside
      if (beside) {
        if (!target) return false
        const split = withPaneSplit(
          target,
          beside.paneId,
          side,
          beside.screen ?? null,
          undefined,
          beside.forChat,
        )
        if (split === target) return false
        const anchor = tabPaneIds(target).indexOf(beside.paneId)
        if (
          current.activeTab.id === command.tabId &&
          !reducedMotion &&
          tabColumns(split) > tabColumns(target)
        ) {
          pendingPanelEntryRef.current = {
            tabId: target.id,
            column: side === 'left' ? anchor : anchor + 1,
            direction: side,
          }
        }
        if (edgeNudge) {
          saveEdgeAddDiscovered()
          setEdgeNudge(false)
        }
        if (beside.screen && current.activeTab.id === command.tabId)
          pendingMobileScreenRef.current = {
            screen: beside.screen,
            forChat: beside.forChat ?? undefined,
          }
        current.addColumn(command.tabId, side, beside)
        return true
      }
      if (!target || tabColumns(target) >= MAX_COLUMNS) {
        if (
          command.type === 'add' &&
          command.mobileIndex !== undefined &&
          pendingMobileColumnRef.current?.tabId === command.tabId &&
          pendingMobileColumnRef.current.index === command.mobileIndex
        ) {
          pendingMobileColumnRef.current = null
        }
        return false
      }

      if (
        command.type === 'add' &&
        command.mobileIndex !== undefined &&
        pendingMobileColumnRef.current?.tabId === command.tabId &&
        pendingMobileColumnRef.current.index === command.mobileIndex
      ) {
        pendingMobileColumnRef.current = {
          tabId: command.tabId,
          index: tabColumns(target),
          armed: true,
        }
      }

      if (current.activeTab.id === command.tabId) {
        if (!reducedMotion) {
          pendingPanelEntryRef.current = {
            tabId: target.id,
            column: side === 'left' ? 0 : tabColumns(target),
            direction: side,
          }
        }
      }
      if (edgeNudge) {
        saveEdgeAddDiscovered()
        setEdgeNudge(false)
      }
      current.addColumn(command.tabId, side)
      return true
    },
    [edgeNudge, focusMobilePanel, reducedMotion],
  )

  const startPanelCommand = useCallback(
    (command: PendingPanelCommand) => {
      setPanelCommandInFlight(workspaceSignatureRef.current)
      if (!executePanelCommand(command)) {
        // A model no-op still releases the gate and wakes the next command.
        setPanelCommandInFlight(null)
      }
    },
    [executePanelCommand, setPanelCommandInFlight],
  )

  const dispatchPanelCommand = useCallback(
    (command: PendingPanelCommand) => {
      if (
        panelMotionActiveRef.current ||
        exitingPanelRef.current ||
        panelCommandInFlightRef.current !== null ||
        isResizingRef.current ||
        panelDragRef.current !== null ||
        pendingPanelRemovalsRef.current.length > 0 ||
        queuedPanelCommandsRef.current.length > 0
      ) {
        if (enqueuePanelCommand(queuedPanelCommandsRef.current, command)) {
          setPanelCommandRevision((revision) => revision + 1)
        }
        return
      }

      startPanelCommand(command)
    },
    [startPanelCommand],
  )

  useLayoutEffect(() => {
    dispatchPanelCommandRef.current = dispatchPanelCommand
    return () => {
      if (dispatchPanelCommandRef.current === dispatchPanelCommand) {
        dispatchPanelCommandRef.current = null
      }
    }
  }, [dispatchPanelCommand])

  useLayoutEffect(() => {
    const commands: WorkspacePanelCommands = {
      openScreen: (screen, placement) =>
        dispatchPanelCommand({
          type: 'open',
          screen,
          tabId: activeTab.id,
          placement: askedFrom(activeTab, screen, placement),
        }),
      split: (side, beside) =>
        dispatchPanelCommand({
          type: 'add',
          tabId: activeTab.id,
          side,
          beside,
        }),
    }
    commandsRef.current = commands
    return () => {
      if (commandsRef.current === commands) commandsRef.current = null
    }
  }, [activeTab, commandsRef, dispatchPanelCommand])

  useEffect(() => {
    // A no-op command still increments this revision so the queue advances.
    void panelCommandRevision
    // A committed workspace snapshot acknowledges the previous command.
    void workspaceSignature
    if (
      panelMotionActive ||
      exitingPanelRef.current ||
      panelCommandInFlightRef.current !== null ||
      isResizing ||
      panelDrag !== null ||
      pendingPanelRemovalsRef.current.length > 0
    )
      return
    const next = queuedPanelCommandsRef.current.shift()
    if (next) startPanelCommand(next)
  }, [
    panelCommandRevision,
    panelMotionActive,
    isResizing,
    panelDrag,
    startPanelCommand,
    workspaceSignature,
  ])

  const panelCommandQueued = queuedPanelCommandsRef.current.length > 0
  const panelRemovalQueued = pendingPanelRemovalsRef.current.length > 0
  const panelInteractionDisabled =
    panelMotionActive ||
    panelWritePending ||
    panelCommandQueued ||
    panelRemovalQueued ||
    isResizing

  // "Close other panes": one write, no exit motion (several panes leaving
  // at once would only be noise), behind the unsaved-work guard.
  const requestOnlyPane = useCallback(
    (paneId: string) => {
      const others = paneIds.filter((id) => id !== paneId)
      if (others.length === 0) return
      onRequestClosePanes(activeTab.id, others, () => {
        const current = workspaceRef.current
        const tab = current.tabs.find(
          (candidate) => candidate.id === activeTab.id,
        )
        if (!tab || !tabPaneIds(tab).includes(paneId)) return
        for (const id of others) noteClosing(tab, id)
        setPanelCommandInFlight(workspaceSignatureRef.current)
        current.keepOnlyPane(activeTab.id, paneId)
      })
    },
    [activeTab.id, onRequestClosePanes, paneIds, setPanelCommandInFlight],
  )

  /** What the tab shows the chat a pane belongs to, else the one used last. */
  const screensOpenFor = (paneId: string) =>
    screensForChat(
      activeTab,
      chatsShownIn(activeTab).find((chat) => chat.paneId === paneId)?.chatId ??
        chatOfPanel(activeTab, paneId)?.chatId ??
        askingChatIn(activeTab),
    ).filter((candidate): candidate is TabScreen => candidate !== null)
  // An empty column offers what the split menu offers: a page already open in
  // this tab is not opened twice (a page finds its column by screen).
  const emptyPaneOptions = (paneId: string) =>
    screenOptions.filter(
      (option) => !screensOpenFor(paneId).includes(option.value),
    )

  /** Whose panel the pane shows, where a chat is on screen to own it. */
  const paneChatAction = (
    paneId: string,
    screen: TabScreen,
  ): PaneActions['chat'] => {
    const asking = askingChatIn(activeTab)
    if (!asking || !workspace.panelsFollowChat || isChatScreen(screen)) return
    // It holds unsaved settings, which wouldn't outlive a change of chats.
    if (screen === 'workers') return
    return {
      inEveryChat: activeTab.paneChats?.[paneId] === undefined,
      setInEveryChat: (next) =>
        workspace.givePaneToChat(activeTab.id, paneId, next ? null : asking),
    }
  }

  const closePaneTabOf = (paneId: string, paneTabId: string) => {
    // The keyboard was in the tab that goes: back to the chat it belongs to.
    const inTab = containerRef.current
      // The page, not its tab in the strip, which carries the same id.
      ?.querySelector(
        `[data-pane-tab-id="${CSS.escape(paneTabId)}"]:not([role="tab"])`,
      )
      ?.contains(document.activeElement)
    // A pane that fills the workspace stays, and its chat is out of sight.
    const next = !inTab
      ? -1
      : fullPane === paneId
        ? paneIds.indexOf(paneId)
        : chatColumnOf(activeTab, paneId)
    workspace.closePaneTab(activeTab.id, paneId, paneTabId)
    if (next >= 0)
      containerRef.current
        ?.querySelector<HTMLElement>(`[data-workspace-panel="${next}"]`)
        ?.focus({ preventScroll: true })
  }

  /** A chat pane's button for one of its pages (`PageRegistration.chatButton`). */
  const togglePageBeside = (chatPaneId: string, screen: TabScreen) => {
    const pageId = extPageIdForScreen(screen)
    const chatId = chatsShownIn(activeTab).find(
      (chat) => chat.paneId === chatPaneId,
    )?.chatId
    if (pageId === null || !chatId) return
    const column = columnForChat(activeTab, screen, chatId)
    const paneId = paneIds[column]
    // Out of sight behind a pane that fills the workspace: opening brings it back.
    if (column < 0 || (fullPane !== null && fullPane !== paneId)) {
      requestPanelOpen({ pageId, conversationId: chatId })
      return
    }
    // In front of other tabs of its pane, only its own tab goes.
    const paneTabs = paneTabsOf(activeTab, paneId)
    const paneTab = paneTabs.find((entry) => entry.screen === screen)
    if (paneTab && paneTabs.length > 1)
      onRequestClosePaneTab(activeTab.id, paneTab.id, () =>
        closePaneTabOf(paneId, paneTab.id),
      )
    else
      onRequestClosePanes(activeTab.id, [paneId], () =>
        requestPanelRemoval(column),
      )
  }

  const resetSizes = () => {
    if (enteringPanel || exitingPanelRef.current) return
    const equal = Array.from({ length: columns }, () => 1 / columns)
    commitPendingRef.current = false
    dragSizesRef.current = equal
    setDragSizes(equal)
    commitResize()
  }

  const requestPanelReorder = useCallback(
    (paneId: string, targetPaneId: string) => {
      if (paneId === targetPaneId) return
      const current = workspaceRef.current
      const tab = current.tabs.find(
        (candidate) => candidate.id === activeTab.id,
      )
      const currentPaneIds = tab ? tabPaneIds(tab) : []
      if (
        !currentPaneIds.includes(paneId) ||
        !currentPaneIds.includes(targetPaneId) ||
        panelMotionActiveRef.current ||
        exitingPanelRef.current ||
        panelCommandInFlightRef.current !== null ||
        isResizingRef.current ||
        pendingPanelRemovalsRef.current.length > 0 ||
        queuedPanelCommandsRef.current.length > 0
      )
        return
      current.reorderPanel(activeTab.id, paneId, targetPaneId)
    },
    [activeTab.id],
  )

  const dropPanel = useCallback(
    (targetPaneId: string) => {
      const sourcePaneId = panelDragRef.current?.paneId
      clearPanelDrag()
      if (sourcePaneId) requestPanelReorder(sourcePaneId, targetPaneId)
    },
    [clearPanelDrag, requestPanelReorder],
  )

  return (
    // The edge add zones are absolutely positioned siblings of the scroller,
    // not children: their nudge/preview transforms push past the scroller's
    // edge and would count toward its scrollWidth, flashing a classic
    // horizontal scrollbar that steals height from every pane (MOT-5202).
    <div
      className={cn(
        'relative flex min-h-0 flex-1',
        fullPane !== null && 'flex-col',
      )}
    >
      {fullPane !== null ? (
        <ExpandedPaneBar
          count={columns}
          onShowAll={() => {
            showAllPanes()
            const root = paneRoot(fullPane)
            if (root) focusPane(root)
          }}
        />
      ) : null}
      <section
        ref={containerRef}
        className="relative flex min-h-0 min-w-0 flex-1 overflow-hidden pb-0 sm:overflow-x-auto sm:overflow-y-hidden sm:px-1 sm:pb-1.5"
        aria-label="workspace panels"
      >
        {Array.from({ length: columns }, (_, column) => {
          const screen = activeTab.screens[column] ?? null
          const paneId = paneIds[column]
          const selectedOnMobile = column === shownMobilePanel
          const isAway = fullPane !== null && fullPane !== paneId
          const isDragged = panelDrag?.paneId === paneId
          const isDropTarget =
            panelDrag?.overPaneId === paneId && panelDrag.paneId !== paneId
          const isExiting =
            exitingPanel?.tabId === activeTab.id &&
            exitingPanel.paneId === paneId
          const isEntering =
            !isExiting &&
            enteringPanel?.tabId === activeTab.id &&
            enteringPanel.paneId === paneId
          const motionDirection = isExiting
            ? exitingPanel.direction
            : isEntering
              ? enteringPanel.direction
              : undefined
          // 'right' only for the rightmost column of a multi-column tab —
          // a full-width single column keeps the default 'left' orientation.
          const panelSide: PanelSide =
            columns > 1 && column === columns - 1 ? 'right' : 'left'
          // The header ✕ on every screen: in a split the column goes; the
          // last column detaches its screen instead (back to the attach
          // affordance) — a tab never loses its final pane.
          const closePane = () =>
            onRequestClosePanes(activeTab.id, [paneId], () => {
              if (columns > 1) return requestPanelRemoval(column)
              noteClosing(activeTab, paneId)
              workspace.detachScreen(activeTab.id, column)
            })
          const pane = (
            <section
              key="panel"
              // ×1000: flex-grow sums below 1 only distribute that fraction
              // of the free space — scaling keeps the ratios AND fills the row.
              style={
                {
                  '--panel-grow': sizes[column] * 1000,
                } as CSSProperties
              }
              className={cn(
                'group/panel relative flex min-h-0 min-w-full basis-full shrink-0 flex-col overflow-hidden',
                // A phone shows one panel at a time, picked with the header
                // dots; no sideways swiping.
                !selectedOnMobile && 'max-sm:hidden',
                'data-[pane-away]:hidden',
                'focus-visible:ring-inset focus-visible:ring-3 focus-visible:outline-none focus-visible:ring-ring/50',
                'sm:min-w-[17.5rem] sm:basis-0 sm:shrink sm:grow-[var(--panel-grow)]',
                isDragged && 'opacity-60',
                isDropTarget &&
                  'z-10 ring-3 outline-none ring-inset ring-ring/50',
                isEntering &&
                  (motionDirection === 'left'
                    ? 'workspace-panel-enter-left'
                    : 'workspace-panel-enter-right'),
                isExiting &&
                  (motionDirection === 'left'
                    ? 'workspace-panel-exit-left pointer-events-none'
                    : 'workspace-panel-exit-right pointer-events-none'),
              )}
              data-workspace-panel={column}
              data-workspace-pane-id={paneId}
              data-pane-away={isAway || undefined}
              onPointerDownCapture={() => onPaneInteraction(paneId)}
              onFocusCapture={() => onPaneInteraction(paneId)}
              data-panel-drag-state={
                isDragged ? 'dragging' : isDropTarget ? 'target' : undefined
              }
              data-motion-state={
                isEntering ? 'entering' : isExiting ? 'exiting' : 'idle'
              }
              inert={isExiting || undefined}
              aria-hidden={isExiting || undefined}
              aria-label={`panel ${column + 1} of ${columns}`}
              tabIndex={-1}
              onDragOver={(event) => {
                if (!panelDragRef.current) return
                event.preventDefault()
                event.dataTransfer.dropEffect = 'move'
                targetPanelDrag(paneId)
              }}
              onDrop={(event) => {
                if (!panelDragRef.current) return
                event.preventDefault()
                dropPanel(paneId)
              }}
              onAnimationEnd={(event) => {
                const rootGeometryFinished =
                  event.target === event.currentTarget &&
                  (event.animationName === 'workspace-panel-expand' ||
                    event.animationName === 'workspace-panel-collapse')
                const mobileSurfaceFinished =
                  !desktopPanelMotion &&
                  event.target !== event.currentTarget &&
                  event.animationName.startsWith('workspace-panel-surface-')
                if (
                  isEntering &&
                  enteringPanel &&
                  (rootGeometryFinished || mobileSurfaceFinished)
                ) {
                  clearPanelEntry(enteringPanel.token)
                }
                if (
                  isExiting &&
                  exitingPanel &&
                  (rootGeometryFinished || mobileSurfaceFinished)
                ) {
                  finalizePanelExit(exitingPanel.token)
                }
              }}
            >
              {columns > 1 && fullPane === null ? (
                <PanelDragHandle
                  index={column}
                  count={columns}
                  disabled={panelInteractionDisabled}
                  dragging={isDragged}
                  onDragStart={(event) => startPanelDrag(paneId, event)}
                  onDragEnd={clearPanelDrag}
                  onMove={(nextIndex) => {
                    const targetPaneId = paneIds[nextIndex]
                    if (targetPaneId) requestPanelReorder(paneId, targetPaneId)
                  }}
                />
              ) : null}
              {/* On desktop the header's foot hairline is the pane's top
                  edge: the active tab paints over it to open into the pane.
                  A top border of the pane's own would run under that tab as
                  a second line, so the surface draws its sides and foot.
                  A phone draws none: the pane fills the screen and its own
                  header's hairline is the only line under the app bar, but
                  for the row that says whose panel it is. */}
              <div className="workspace-panel-surface flex min-h-0 min-w-full flex-1 flex-col overflow-hidden border-edge bg-panel sm:min-w-[17.5rem] sm:rounded-b-sm sm:border sm:border-t-0">
                {screen === null ? (
                  <EmptyPane
                    screenOptions={emptyPaneOptions(paneId)}
                    onAttach={(next) =>
                      workspace.attachScreen(activeTab.id, column, next)
                    }
                    onRemove={
                      columns > 1
                        ? () =>
                            onRequestClosePanes(activeTab.id, [paneId], () =>
                              requestPanelRemoval(column),
                            )
                        : undefined
                    }
                  />
                ) : (
                  <PaneActionsProvider
                    actions={
                      desktopPanelMotion
                        ? {
                            split: (side, next) =>
                              dispatchPanelCommand({
                                type: 'add',
                                tabId: activeTab.id,
                                side,
                                beside: {
                                  paneId,
                                  screen: next,
                                  forChat:
                                    chatOfPanel(activeTab, paneId)?.chatId ??
                                    askingChatIn(activeTab),
                                },
                              }),
                            closeOthers:
                              columns > 1
                                ? () => requestOnlyPane(paneId)
                                : undefined,
                            toggleFull:
                              columns > 1
                                ? () =>
                                    fullPane === paneId
                                      ? showAllPanes()
                                      : expandPane(activeTab, paneId)
                                : undefined,
                            full: fullPane === paneId,
                            openScreens: screensOpenFor(paneId),
                            togglePage: (page) =>
                              togglePageBeside(paneId, page),
                            chat: paneChatAction(paneId, screen),
                            busy: panelInteractionDisabled,
                          }
                        : undefined
                    }
                  >
                    <PaneOwner tab={activeTab} paneId={paneId} />
                    <ClosedPagesContext.Provider value={closedPages}>
                      <PaneScreens
                        tab={activeTab}
                        paneVisible={
                          !isExiting &&
                          !isAway &&
                          (!singleColumn || selectedOnMobile)
                        }
                        paneId={paneId}
                        screen={screen}
                        panelSide={panelSide}
                        screenOptions={screenOptions}
                        extPageTitles={extPageTitles}
                        onClosePane={closePane}
                        onActivate={(paneTabId) =>
                          workspace.activatePaneTab(
                            activeTab.id,
                            paneId,
                            paneTabId,
                          )
                        }
                        onCloseTab={(paneTabId) =>
                          onRequestClosePaneTab(activeTab.id, paneTabId, () =>
                            closePaneTabOf(paneId, paneTabId),
                          )
                        }
                        onMove={(from, to) =>
                          workspace.movePaneTab(activeTab.id, paneId, from, to)
                        }
                      />
                    </ClosedPagesContext.Provider>
                  </PaneActionsProvider>
                )}
              </div>
            </section>
          )
          return (
            <Fragment key={`${activeTab.id}:${paneId}`}>
              {column > 0 && fullPane === null ? (
                <ResizeHandle
                  key="divider"
                  value={sizes[column - 1] * 100}
                  disabled={panelInteractionDisabled || panelDrag !== null}
                  motionState={
                    column === exitingDivider
                      ? 'exiting'
                      : column === enteringDivider
                        ? 'entering'
                        : undefined
                  }
                  onResize={(delta) => resizePair(column - 1, delta)}
                  onCommit={commitResize}
                  onReset={resetSizes}
                  onResizeStart={startResize}
                  onResizeEnd={endResize}
                  containerWidth={() =>
                    containerRef.current?.getBoundingClientRect().width ?? 0
                  }
                />
              ) : null}
              {pane}
            </Fragment>
          )
        })}
      </section>

      {columns < MAX_COLUMNS && fullPane === null ? (
        <>
          <EdgeAddZone
            side="left"
            columns={columns}
            disabled={panelInteractionDisabled || panelDrag !== null}
            nudge={edgeNudge}
            onAdd={() => addEdgeColumn('left')}
          />
          <EdgeAddZone
            side="right"
            columns={columns}
            disabled={panelInteractionDisabled || panelDrag !== null}
            nudge={edgeNudge}
            onAdd={() => addEdgeColumn('right')}
          />
        </>
      ) : null}
    </div>
  )
}

interface ScreenBodyProps {
  screen: TabScreen
  visible: boolean
  /** Which side of the tab this column occupies (forwarded to ext pages). */
  panelSide: PanelSide
  /** Hosting workspace tab id (forwarded to ext pages for per-tab state). */
  tabId: string
  /** Hosting pane id; the key under which the page reports unsaved work. */
  paneId: string
  /** The chat this screen belongs to; `null` when every chat shares it. */
  chatId: string | null
  /** Close this pane — the standard PageHeader ✕ on screens that carry it. */
  onClose: () => void
}

/** One workspace-tab column: the page (or chat view) the screen names.
 Configuration never appears here — it opens as an overlay page. */
function ScreenBody({
  screen,
  visible,
  panelSide,
  tabId,
  paneId,
  chatId,
  onClose,
}: ScreenBodyProps) {
  // The working dir of the page's chat (the active one when every chat shares
  // the page), forwarded live so ext pages (e.g. the shell explorer) can
  // follow the chat's folder in a split.
  const { active, conversations, conversationRecords } = useConversationsCtx()
  const pageChat = chatId
    ? (conversationRecords ?? conversations).find((row) => row.id === chatId)
    : active
  const conversationId = sessionIdForChatScreen(screen)
  const decisionBinding = useDecisionChatBinding(conversationId ?? '')
  const decisionCopy =
    conversationId &&
    (conversationRecords ?? conversations).find(
      (row) => row.id === conversationId,
    )?.sessionMetadata?.side_chat_question
  const setDirty = useCallback(
    (dirty: boolean | string) =>
      setPaneDirty(
        tabId,
        paneId,
        dirty === false ? false : dirty === true ? 'Unsaved changes' : dirty,
      ),
    [tabId, paneId],
  )
  const extId = extPageIdForScreen(screen)
  const commands = usePaneCommandsApi(
    extId ?? screen,
    extId === null ? firstPartyPageTitle(screen) : undefined,
    paneId,
  )
  if (isChatScreen(screen)) {
    if (conversationId && (decisionBinding || decisionCopy))
      return <DecisionSideChat sessionId={conversationId} onClose={onClose} />
    // The compact header variant — a tab column is width-constrained the
    // same way the old side dock was, especially in two-column layouts.
    return (
      <ChatPanel
        density="dock"
        panelSide={panelSide}
        onRequestClose={onClose}
        conversationId={conversationId ?? undefined}
        paneKey={chatPaneKey(tabId, paneId)}
        commands={commands}
      />
    )
  }
  if (extId !== null) {
    return (
      <ExtPage
        pageId={extId}
        visible={visible}
        panelSide={panelSide}
        tabId={tabId}
        paneId={paneId}
        onRequestClose={onClose}
        setDirty={setDirty}
        commands={commands}
        workingDir={pageChat?.workingDir ?? null}
        conversationId={chatId ?? active?.id ?? null}
        ownedByChat={chatId !== null}
      />
    )
  }
  if (screen === 'workers')
    return (
      <Workers
        onRequestClose={onClose}
        commands={commands}
        panelSide={panelSide}
        tabId={tabId}
        paneId={paneId}
        setDirty={setDirty}
      />
    )
  return <TracesV2 onRequestClose={onClose} commands={commands} />
}

interface PaneScreensProps {
  tab: WorkspaceTab
  paneVisible: boolean
  paneId: string
  /** The screen the pane shows. */
  screen: TabScreen
  panelSide: PanelSide
  screenOptions: readonly ScreenOption[]
  extPageTitles: ReadonlyMap<string, string>
  /** Close the whole pane (its last tab, or its page's own close). */
  onClosePane: () => void
  onActivate: (paneTabId: string) => void
  /** Close one tab of a pane that has several. */
  onCloseTab: (paneTabId: string) => void
  onMove: (from: number, to: number) => void
}

/**
 * A pane's screens: the one on show, and any it keeps open behind it as
 * browser-style tabs (`lib/pane-tabs.ts`). Every tab stays mounted, hidden
 * but laid out at the pane's size, so switching back finds it as it was:
 * its scroll, its selection, its unsaved work. Each tab is its own pane
 * root for focus and keyboard commands, with its own unsaved-work key.
 */
function PaneScreens({
  tab,
  paneVisible,
  paneId,
  screen,
  panelSide,
  screenOptions,
  extPageTitles,
  onClosePane,
  onActivate,
  onCloseTab,
  onMove,
}: PaneScreensProps) {
  const entries = paneTabsOf(tab, paneId)
  const several = entries.length > 1
  const active = entries.find((entry) => entry.screen === screen)
  const closeEntry = (id: string) => (several ? onCloseTab(id) : onClosePane())
  return (
    <>
      {several && active ? (
        <PaneTabStrip
          tabs={entries.map((entry) => {
            const option = screenOptions.find(
              (candidate) => candidate.value === entry.screen,
            )
            return {
              id: entry.id,
              label: option?.label ?? screenLabel(entry.screen, extPageTitles),
              icon: option?.icon ?? AppWindow,
            }
          })}
          activeId={active.id}
          onActivate={onActivate}
          onClose={closeEntry}
          onMove={onMove}
        />
      ) : null}
      <div className="relative flex min-h-0 min-w-0 flex-1 flex-col">
        {entries.map((entry) => {
          const shown = entry.screen === screen
          return (
            <div
              key={entry.id}
              data-pane-tab-id={entry.id}
              data-pane-tab-shown={shown || undefined}
              inert={!shown || undefined}
              aria-hidden={!shown || undefined}
              className={cn(
                'flex min-h-0 min-w-0 flex-1 flex-col',
                // Behind: laid out at full size (so its scroll and layout
                // hold), never painted or reachable.
                !shown && 'invisible absolute inset-0',
              )}
            >
              <ScreenBody
                key={entry.screen}
                screen={entry.screen}
                visible={paneVisible && shown}
                panelSide={panelSide}
                tabId={tab.id}
                paneId={entry.id}
                chatId={tab.paneChats?.[paneId] ?? null}
                onClose={() => closeEntry(entry.id)}
              />
            </div>
          )
        })}
      </div>
    </>
  )
}

interface ConfigurationOverlayProps {
  hasWorkspace?: boolean
  theme: ThemePreference
  onThemeChange: (next: ThemePreference) => void
  onDirtyChange: (dirty: boolean) => void
  tryNavigate: (action: () => void) => boolean
  onClose: () => void
}

/**
 * Console settings in one modal over the workspace — never a tab screen (the
 * tab model rejects it; `screenForView` maps the route to null). The workspace
 * stays mounted underneath, so closing restores the panes exactly as they
 * were. Deep-linkable via `#/configuration` and its worker sub-routes.
 */
export function ConfigurationOverlay({
  hasWorkspace,
  theme,
  onThemeChange,
  onDirtyChange,
  tryNavigate,
  onClose,
}: ConfigurationOverlayProps) {
  return (
    <Dialog
      open
      // A full-page sheet has no "outside": a press on a worker form's
      // portaled popup (a select's list, a menu) must not close settings.
      // Back and Escape are the ways out.
      disablePointerDismissal
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
    >
      <DialogContent
        showCloseButton={false}
        initialFocus={() =>
          document.querySelector<HTMLElement>('[data-settings-focus-root]') ??
          true
        }
        className="fixed inset-0 top-0 left-0 flex h-dvh max-h-none w-screen max-w-none translate-x-0 translate-y-0 flex-col gap-0 rounded-none bg-card p-0 ring-0 sm:max-w-none data-open:animate-none data-closed:animate-none"
      >
        <DialogTitle className="sr-only">Settings</DialogTitle>
        <DialogDescription className="sr-only">
          Configure the ADE and registered workers.
        </DialogDescription>
        <Configuration
          hasWorkspace={hasWorkspace}
          theme={theme}
          onThemeChange={onThemeChange}
          onDirtyChange={onDirtyChange}
          tryNavigate={tryNavigate}
          onClose={onClose}
        />
      </DialogContent>
    </Dialog>
  )
}
