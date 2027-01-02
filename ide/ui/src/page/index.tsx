/**
 * The shell explorer page (page `ide`): an editor-shaped surface over
 * the worker's own functions. One tab strip holds everything the main
 * pane can show: a file (its real content, editable), a diff (one file
 * against one source: the index, a Harness turn, a revision, a recorded
 * change), a file as a commit left it (read-only) and, when docked there,
 * the terminal.
 *
 * What a click opens is decided by the sidebar view it comes from:
 * Explorer opens files, Source control opens index diffs (a file can be
 * open twice, staged and unstaged), Timeline opens the diff of one turn.
 *
 * The sidebar hugs the pane's OUTER edge (`panelSide`), and the UI state
 * (browsed root, open tabs per folder, expanded folders, view, diff
 * options, terminal layout) persists per pane (`paneId`, `pane-scope.ts`)
 * under the worker's data directory (`shell::ui-state::get`/`set`,
 * `persist.ts`). The same page can be open
 * several times in one workspace tab, each pane on its own folder with
 * its own terminals and its own live observers.
 */

import {
  Button,
  ConfirmDialog,
  DirectoryPicker,
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  type Host,
  PageBody,
  PageHeader,
  PageMain,
  type PageRenderProps,
  PageShell,
  PageSidebar,
  Panel,
  Toggle,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  useConfirm,
} from '@iii-dev/console-ui'
import type { GitStatusEntry } from '@pierre/trees'
import {
  ArrowLeft,
  ArrowRight,
  CircleAlert,
  Ellipsis,
  Eye,
  EyeOff,
  FolderX,
  GitGraph,
  PanelLeft,
  PanelRight,
  RefreshCw,
  SquareTerminal,
  Terminal,
} from '@iii-workers/icons'
import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from 'react'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useFolderOpening } from './use-folder-opening'
import { ActivityBar, SIDE_VIEWS, type SideView } from './ActivityBar'
import { selectSideView } from './side-view'
import { useHead } from './worktree-head'
import { EditorWarmup } from './EditorWarmup'
import { editorFontStack, useEditorPrefs } from './editor-prefs'
import { createFilePrefetcher } from './file-prefetch'
import { BranchChangesView } from './BranchChangesView'
import { isProtectedPath } from './protected-paths'
import {
  type MissingPaths,
  missingAfterChanges,
  missingFromStats,
  NO_MISSING,
  pruneMissing,
  withMissing,
  withMissingPaths,
} from './missing-files'
import { type CoderInfo, coderInfo, coderReadFile, coderStatFiles, joinPath, workspaceHome, workspaceValidate } from './coder'
import { createTurnCache, loadDiffContents, sameDiffContents } from './diff-load'
import { type DiffSource, diffSourceFollowsDisk } from './diff-source'
import { DEFAULT_DIFF_OPTIONS, DiffTab, type DiffOptions, type DiffTabActions, type DiffTabState } from './DiffTab'
import { EditorTabs } from './EditorTabs'
import { type EditorCache, EditorPane, type ReferenceDelivery, RevisionPane } from './EditorPane'
import { keepUnsavedEdits, refreshCleanEditorCacheEntry, rejoinKeptEdits, takeUnsavedEdits } from './editor-cache'
import { copyText } from '@iii-dev/console-ui/format'
import { createEntry, deleteEntry, duplicateFile, duplicateName, renameEntry } from './file-actions'
import { createObjectUrlRegistry } from './file-bytes'
import { type ExplorerActions, FilesTab } from './FilesTab'
import { NewWorkerDialog } from './NewWorkerDialog'
import { entryFile, type ScaffoldResult } from './new-worker'
import { type GitChange, type GitState, gitChanges } from './git'
import type { CommitDetails, CommitFile } from './git-log-window'
import { gitDiscard } from './git-actions'
import type { KeptPlaces } from './kept-place'
import { EDITOR_FULL_READ_BUDGET } from './large-file'
import { watchGit } from './git-watch'
import { inTurn } from './in-turn'
import { useWorkspaceChanges } from './live'
import {
  canGoBack,
  canGoForward,
  EMPTY_HISTORY,
  forgetPath,
  goBack,
  goForward,
  type NavHistory,
  pushLocation,
  recentPaths,
} from './nav-history'
import { paneScopeToken, paneStateKey } from './pane-scope'
import { contextFilePath, parseShellPanelContext } from './panel-context'
import { isQuickOpenKey, QUICK_OPEN_SHORTCUT, quickOpenPlatform } from './quick-open'
import { QuickOpen } from './QuickOpen'
import { recordFileUse } from './file-use'
import { dirname, isUnder } from './paths'
import { createTabUiStateSaver, loadTabUiState, type TabUiState, type TerminalDock } from './persist'
import {
  EMPTY_ROOT_MEMORY,
  parseRootMemory,
  recallRoot,
  rememberRoot,
  type RootMemory,
  serializeRootMemory,
} from './root-memory'
import { SearchTab, type SearchRequest } from './SearchTab'
import { ShellLauncher } from './ShellLauncher'
import { SourceControlTab } from './SourceControlTab'
import { registerWorktreesPage, type SwitchOutcome, type WorktreesPage } from './use-worktree-ops'
import { WorktreeMenu } from './WorktreeSwitcher'
import { DockPanel } from './DockPanel'
import type { GitWindowRequest } from './branch-menu'
import { GitCompareTab } from './GitCompareTab'
import { type GitTab, GitToolWindow } from './GitToolWindow'
import {
  activateTab,
  activeTab as activeTabOf,
  closeTab,
  compareTarget,
  cycleTab,
  diffTarget,
  EMPTY_TABS,
  fileTabId,
  fileTarget,
  findTab,
  lastSegments,
  openPinned,
  openPreview,
  persistedTabs,
  pinTab,
  restoreTabs,
  revisionTarget,
  tabFilePaths,
  type TabTarget,
  type TabsState,
  tabIdFor,
} from './tabs'
import { createTerminalWorkspace, normalizeTerminalWorkspace, reduceTerminalWorkspace } from './terminal-layout'
import type { TerminalOutputRouter } from './terminal-output-router'
import type { TerminalConnectionCoordinator } from './terminal-session-state'
import { queueTerminalStartupCommand } from './terminal-startup'
import { TerminalPanel } from './TerminalPanel'
import { TimelineTab } from './TimelineTab'
import { TurnReviewBridge } from './TurnReviewBridge'
import type { TreeChange } from './tree-model'
import { describeRevert, revertTurn } from './turn-revert'
import { useHarnessTurn, useTurnsChanged } from './turn'
import { fetchSessionTurns, relativeToRoot, type SessionTurnSummary, turnTitle } from './turns'
import { useCompareRefs } from './use-compare-refs'
import { useSourceControl } from './use-source-control'
import { useWorkspaceTree } from './use-workspace-tree'
import { WorkspaceBrowser } from './WorkspaceBrowser'

import {
  acknowledgeUnavailableWorkingDirectory,
  acknowledgeValidatedWorkingDirectory,
  deepLinkRootTarget,
  ownsRequestToken,
  ownsScopedRequestToken,
  type RootTargetValidation,
  rebasePathAfterValidation,
  rootValidationRetryDelay,
  type ScopedRequestToken,
  validateRootTarget,
  workingDirectoryFollowRetryDelay,
  workingDirectoryNeedsFollow,
  workingDirectoryRetryMessage,
} from './working-dir-sync'

type RootChangeOutcome = RootTargetValidation['outcome'] | 'declined'

type WorkingDirectoryHost = Host & {
  chat?: {
    requestWorkingDirectoryChange?(request: { sessionId: string; path: string }): boolean
  }
}

const SIDEBAR_DEFAULT_WIDTH = 300
const SIDEBAR_MIN_WIDTH = 220
const SIDEBAR_MAX_WIDTH = 600
const TERMINAL_BOTTOM_DEFAULT_SIZE = 280
const TERMINAL_RIGHT_DEFAULT_SIZE = 480
const LIVE_COALESCE_MS = 400
const NO_RECENT: readonly string[] = []
const NO_GLOBS: readonly string[] = []

function clampTerminalSize(size: number | undefined, fallback: number): number {
  if (size === undefined || !Number.isFinite(size)) return fallback
  return Math.min(1200, Math.max(160, Math.round(size)))
}

function isSideView(value: unknown): value is SideView {
  return value === 'files' || value === 'search' || value === 'scm' || value === 'timeline'
}

interface DiffCacheEntry {
  /** The change that was last asked about, and the one `state` was asked for. */
  epoch: number
  shown: number
  state: DiffTabState
}

/** The width up to which the sidebar and the Git window cover the editor. */
const NARROW_PX = 720

export function ShellExplorerPage({
  host,
  terminalRouter,
  panelSide,
  tabId,
  paneId,
  onRequestClose,
  workingDir,
  panelContext,
  conversationId,
  commands,
  setDirty,
}: { host: Host; terminalRouter: TerminalOutputRouter } & PageRenderProps) {
  const theme = host.useTheme()
  // Everything this instance keeps for itself is keyed by the pane.
  const paneKey = paneStateKey(tabId, paneId)
  const paneScope = paneScopeToken(paneKey)
  const harnessTurn = useHarnessTurn(host, conversationId, paneScope)

  // ── root ──
  const [info, setInfo] = useState<CoderInfo | null>(null)
  const [infoError, setInfoError] = useState<string | null>(null)
  const [restored, setRestored] = useState<TabUiState | null | 'loading'>('loading')
  const [root, setRoot] = useState<string | null>(null)
  // The root the picker is validating right now: the select holds this
  // value so the choice never appears to snap back, and the files pane
  // says what it is opening instead of sitting empty.
  const [pendingRoot, setPendingRoot] = useState<string | null>(null)
  // A folder picked here sticks across reloads, whatever the chat says.
  const [rootPinned, setRootPinned] = useState(false)
  // What was open in the folders this pane browsed before.
  const rootMemoryRef = useRef<RootMemory>(EMPTY_ROOT_MEMORY)
  const rootRef = useRef(root)
  rootRef.current = root
  const workingDirRef = useRef(workingDir ?? null)
  workingDirRef.current = workingDir ?? null
  const conversationIdRef = useRef(conversationId)
  conversationIdRef.current = conversationId
  // Work that outlives this page (a worktree merge finishing after its
  // workspace tab closed) checks this before it asks or moves anything.
  const mountedRef = useRef(true)
  useEffect(() => {
    mountedRef.current = true
    return () => {
      mountedRef.current = false
    }
  }, [])
  const acknowledgedWorkingDirRef = useRef<string | null>(null)
  const workingDirFollowRequestSeqRef = useRef(0)
  const workingDirFollowPendingRef = useRef<{ path: string; request: number } | null>(null)
  const workingDirRetryRef = useRef({ path: null as string | null, failures: 0 })
  const workingDirRetryTimerRef = useRef<number | null>(null)
  const manualRootRequestSeqRef = useRef(0)
  const manualRootActiveRequestRef = useRef<number | null>(null)
  const [workingDirError, setWorkingDirError] = useState<string | null>(null)
  const [workingDirRetryEpoch, setWorkingDirRetryEpoch] = useState(0)
  const [rootChangeSettledEpoch, setRootChangeSettledEpoch] = useState(0)
  const rootGenerationRef = useRef(0)
  const rootResolveSeqRef = useRef(0)
  /** The latest root change that an opening from the chat began. */
  const openingResolveSeqRef = useRef(-1)
  const rootTransitionRef = useRef(false)

  // ── views and panes ──
  const [sideTab, setSideTab] = useState<SideView>('files')
  // Show Diff with Working Tree: the full ref the Changes view compares.
  const [branchChanges, setBranchChanges] = useState<string | null>(null)
  // Another folder is another repository: the comparison was the last one's.
  const [comparedRoot, setComparedRoot] = useState(root)
  if (comparedRoot !== root) {
    setComparedRoot(root)
    setBranchChanges(null)
    if (sideTab === 'changes') setSideTab('scm')
  }
  const [browsePath, setBrowsePath] = useState<string | null>(null)
  const [searchRequest, setSearchRequest] = useState<SearchRequest | null>(null)
  const [goToLineSeq, setGoToLineSeq] = useState(0)
  const [quickOpen, setQuickOpen] = useState(false)
  const [collapsed, setCollapsed] = useState(false)
  const [narrow, setNarrow] = useState(false)
  // The sidebar's top row, where the open view renders its header.
  // A callback ref, not useRef: the page renders a placeholder shell before
  // the workspace frame exists, so an effect that reads a ref once would
  // observe nothing.
  const [frameEl, setFrameEl] = useState<HTMLDivElement | null>(null)

  // ── terminal ──
  const [terminalOpen, setTerminalOpen] = useState(false)
  // Mounted from its first opening on and only hidden after: unmounting
  // detached every shell. Not before, since mounting spawns a shell per pane.
  const [terminalMounted, setTerminalMounted] = useState(false)
  if (terminalOpen && !terminalMounted) setTerminalMounted(true)
  // The Git tool window shares the docked panel with the terminal.
  const [gitOpen, setGitOpen] = useState(false)
  // Mounted from its first opening, then hidden rather than unmounted: the
  // terminal and the Git window trade the dock, and a remount re-read the
  // refs, a page of the log and every worktree, and lost the selection.
  const [gitMounted, setGitMounted] = useState(false)
  if (gitOpen && !gitMounted) setGitMounted(true)
  const [gitTab, setGitTab] = useState<GitTab>('log')
  const [focusCommit, setFocusCommit] = useState<{ sha: string; seq: number } | null>(null)
  const gitToggleRef = useRef<HTMLButtonElement>(null)
  const [terminalDock, setTerminalDock] = useState<TerminalDock>('right')
  // One tool window in the docked panel at a time: a terminal opening there
  // takes it from Git (a terminal in an editor tab leaves Git be). Settled
  // during render, so opening one costs no second pass.
  if (gitOpen && terminalOpen && terminalDock !== 'editor') setGitOpen(false)
  const [terminalActive, setTerminalActive] = useState(false)
  const [terminalBottomSize, setTerminalBottomSize] = useState(TERMINAL_BOTTOM_DEFAULT_SIZE)
  const [terminalRightSize, setTerminalRightSize] = useState(TERMINAL_RIGHT_DEFAULT_SIZE)
  const [terminalWorkspace, dispatchTerminalWorkspace] = useReducer(reduceTerminalWorkspace, '/', createTerminalWorkspace)
  const terminalConnectionCoordinators = useRef(new Map<string, TerminalConnectionCoordinator>()).current
  const terminalLeaseStore = useMemo(() => {
    try {
      return window.localStorage
    } catch {
      return null
    }
  }, [])
  const terminalStorageKey = `iii::shell-ui::terminal-leases::${paneKey}`

  // ── workspace data ──
  // Dot entries are filtered by default (Finder/VS Code convention) —
  // in home-shaped folders they otherwise crowd out every visible name.
  // Dot entries show, as in other IDEs; the eye in the header hides them.
  const [showHidden, setShowHidden] = useState(true)
  const [git, setGit] = useState<GitState | null>(null)
  // Bumps after a git refresh while Source Control shows: its Commit, Stash
  // and History tabs re-read on it (opening the view reads anyway).
  const [gitEpoch, setGitEpoch] = useState(0)
  const scmActiveRef = useRef(false)
  const gitRef = useRef(git)
  gitRef.current = git
  // Bumps whenever the disk (or the index) moved: diff tabs re-read.
  const [diskEpoch, setDiskEpoch] = useState(0)
  const workspaceTree = useWorkspaceTree(host, root, showHidden, rootGenerationRef)
  const tree = workspaceTree.tree
  // The hook's verbs one by one: its object changes with every folder load,
  // and the page's callbacks must not change with it.
  const { refresh: refreshTree, ensurePath, reloadDir, loadingDirs } = workspaceTree
  const treeRef = useRef(tree)
  treeRef.current = tree
  const applyTreeChanges = workspaceTree.applyChanges
  const ensureDir = workspaceTree.ensureDir
  const [expanded, setExpanded] = useState<string[]>([])
  const expandedRef = useRef(expanded)
  expandedRef.current = expanded
  const [reveal, setReveal] = useState<string | null>(null)
  // The New worker dialog's root-relative parent folder; null keeps it closed.
  const [newWorkerBase, setNewWorkerBase] = useState<string | null>(null)

  // ── tabs ──
  const [tabs, setTabs] = useState<TabsState>(EMPTY_TABS)
  const tabsRef = useRef(tabs)
  tabsRef.current = tabs
  const [dirtyPaths, setDirtyPaths] = useState<ReadonlySet<string>>(() => new Set())
  // The open file tabs, for the Search view's "only in open editors".
  const openFilePaths = useMemo(
    () => tabs.tabs.flatMap((tab) => (tab.target.kind === 'file' ? [tab.target.path] : [])),
    [tabs.tabs],
  )
  const [diffOptions, setDiffOptions] = useState<DiffOptions>(DEFAULT_DIFF_OPTIONS)
  const [fileBump, setFileBump] = useState(0)
  // Open file tabs whose file is gone from disk (`missing-files.ts`), and
  // the persisted folder that was gone when the pane came back.
  const [missingPaths, setMissingPaths] = useState<MissingPaths>(NO_MISSING)
  // A protected file (`.env`, keys) reads like a missing one, but it is
  // there: its tab is not struck through, and its pane says why it is shut.
  const protectedGlobs = info?.non_accessible_globs ?? NO_GLOBS
  const basePaths = info?.base_paths ?? NO_GLOBS
  const isProtected = useCallback(
    (path: string | null) => isProtectedPath(path, protectedGlobs, root, basePaths),
    [protectedGlobs, root, basePaths],
  )
  const shownMissing = useMemo(() => {
    const kept = [...missingPaths].filter((path) => !isProtected(path))
    return kept.length === missingPaths.size ? missingPaths : new Set(kept)
  }, [missingPaths, isProtected])
  const [missingRoot, setMissingRoot] = useState<string | null>(null)
  const missingRootRef = useRef<string | null>(null)
  const cacheRef = useRef<EditorCache>(new Map())
  // Unsaved buffers outlive the page (another workspace tab shown): kept
  // under this pane and its folder, they rejoin once the pane is back on
  // that folder (`withKeptEdits`), dirty marks and all.
  useEffect(() => () => keepUnsavedEdits(paneKey, rootRef.current, cacheRef.current), [paneKey])
  const withKeptEdits = useCallback(
    (folder: string, base: TabsState): TabsState => {
      const rejoined = rejoinKeptEdits(takeUnsavedEdits(paneKey, folder), cacheRef.current, base)
      setDirtyPaths((previous) =>
        previous.size === 0 && rejoined.dirty.size === 0 ? previous : rejoined.dirty,
      )
      return rejoined.tabs
    },
    [paneKey],
  )
  const objectUrlsRef = useRef(createObjectUrlRegistry())
  // The file under the pointer is read ahead into the cache (`file-prefetch`),
  // so the click opens it from memory. Protected paths are never read.
  const isProtectedRef = useRef<(path: string | null) => boolean>(() => false)
  const prefetcherRef = useRef<ReturnType<typeof createFilePrefetcher> | null>(null)
  if (prefetcherRef.current === null) {
    prefetcherRef.current = createFilePrefetcher({
      host,
      cache: cacheRef.current,
      resolve: (rel) => {
        const currentRoot = rootRef.current
        if (!currentRoot || isProtectedRef.current(rel)) return null
        return { abs: joinPath(currentRoot, rel), token: rootGenerationRef.current }
      },
      isOpen: (rel) => tabsRef.current.tabs.some((tab) => tab.target.kind === 'file' && tab.target.path === rel),
    })
  }
  const prefetcher = prefetcherRef.current
  isProtectedRef.current = isProtected
  // The code face from Settings: Monaco reads --font-code off its host and
  // the terminal --font-mono, both inherited from the page's root.
  const [editorPrefs] = useEditorPrefs()
  const codeFontStyle = useMemo(() => {
    const stack = editorFontStack(editorPrefs.fontFamily)
    return { '--font-code': stack, '--font-mono': stack } as React.CSSProperties
  }, [editorPrefs.fontFamily])
  useEffect(() => {
    const registry = objectUrlsRef.current
    return () => registry.releaseAll()
  }, [])
  const diffCacheRef = useRef(new Map<string, DiffCacheEntry>())
  const diffPlacesRef = useRef<KeptPlaces>(new Map())
  // What revision tabs read, by tab id (`RevisionPane`).
  const revisionCacheRef = useRef(new Map<string, string>())
  const [diffVersion, setDiffVersion] = useState(0)
  const [revealLineRequest, setRevealLineRequest] = useState<{
    path: string
    line: number
    column?: number
    endLine?: number
    seq: number
  } | null>(null)
  const revealSeqRef = useRef(0)
  /** Clear only the acknowledged request; a newer navigation must remain pending. */
  const onRevealHandled = useCallback((path: string, seq: number) => {
    setRevealLineRequest((pending) => (pending?.path === path && pending.seq === seq ? null : pending))
  }, [])
  // The explorer's Open preview: the file's tab, switched to its rendered view.
  const [previewFileRequest, setPreviewFileRequest] = useState<{ path: string; seq: number } | null>(null)
  const previewSeqRef = useRef(0)
  const onPreviewHandled = useCallback((path: string, seq: number) => {
    setPreviewFileRequest((pending) => (pending?.path === path && pending.seq === seq ? null : pending))
  }, [])
  const historyRef = useRef<NavHistory>(EMPTY_HISTORY)
  const [historyState, setHistoryState] = useState({ back: false, forward: false })
  const navigatingRef = useRef(false)
  const syncHistoryState = useCallback(() => {
    const back = canGoBack(historyRef.current)
    const forward = canGoForward(historyRef.current)
    // Most visits leave both buttons as they were: no render for those.
    setHistoryState((previous) => (previous.back === back && previous.forward === forward ? previous : { back, forward }))
  }, [])

  // ── turns ──
  const [sessionTurns, setSessionTurns] = useState<readonly SessionTurnSummary[]>([])
  const sessionTurnsSeqRef = useRef(0)
  const sessionTurnsKeyRef = useRef('')
  const sessionTurnsShapeRef = useRef('')
  const turnCache = useMemo(() => createTurnCache(host, conversationId), [host, conversationId])
  const [timelineNote, setTimelineNote] = useState<string | null>(null)
  const [reverting, setReverting] = useState<string | null>(null)
  const [pendingDiscard, setPendingDiscard] = useState<GitChange | null>(null)
  const { confirm, dialog: confirmDialog } = useConfirm()

  const activeTab = activeTabOf(tabs)
  const tabVisible = !terminalActive
  const activeFilePath = tabVisible && activeTab?.target.kind === 'file' ? activeTab.target.path : null
  const activeDiff = tabVisible && activeTab?.target.kind === 'diff' ? activeTab.target : null
  const activeRevision = tabVisible && activeTab?.target.kind === 'revision' ? activeTab.target : null
  const activeCompare = tabVisible && activeTab?.target.kind === 'compare' ? activeTab.target : null

  // ── unsaved work ──
  useEffect(() => {
    setDirty?.(dirtyPaths.size === 0 ? false : dirtyPaths.size === 1 ? [...dirtyPaths][0] : true)
  }, [dirtyPaths, setDirty])
  useEffect(() => {
    if (dirtyPaths.size === 0) return
    const warn = (event: BeforeUnloadEvent) => event.preventDefault()
    window.addEventListener('beforeunload', warn)
    return () => window.removeEventListener('beforeunload', warn)
  }, [dirtyPaths])

  // Read at call time: a root change requested by an async action (a
  // worktree merge) must see the edits made while it ran.
  const dirtyPathsRef = useRef(dirtyPaths)
  dirtyPathsRef.current = dirtyPaths
  const confirmDiscardAllEdits = useCallback(async () => {
    const dirty = dirtyPathsRef.current
    if (dirty.size === 0) return true
    // A page that is gone cannot ask, and its dialog would never answer.
    if (!mountedRef.current) return false
    return confirm({
      title: `Discard unsaved changes in ${dirty.size} ${dirty.size === 1 ? 'file' : 'files'}?`,
      description: "Your edits are lost. This can't be undone.",
      confirmLabel: 'Discard changes',
      tone: 'danger',
    })
  }, [confirm])

  // ── boot: worker info + this workspace tab's persisted state ──
  useEffect(() => {
    let cancelled = false
    coderInfo(host)
      .then((out) => {
        if (!cancelled) setInfo(out)
      })
      .catch((err: unknown) => {
        if (!cancelled) setInfoError(errorMessage(err))
      })
    loadTabUiState(host, paneKey, tabId)
      .then((state) => {
        if (!cancelled) setRestored(state)
      })
      .catch(() => {
        if (!cancelled) setRestored(null)
      })
    return () => {
      cancelled = true
    }
  }, [host, paneKey, tabId])

  // Root resolution waits for BOTH. A folder the user picked in this pane
  // outranks the chat's current one (the chat's next move still re-roots
  // the pane); otherwise the chat's working directory is the live source
  // of truth for a split Shell pane and persisted state only names the
  // folder when there is no chat folder. Any of them may be a subfolder
  // of an allowed base path, not just the base paths themselves.
  useEffect(() => {
    if (!info || restored === 'loading' || root !== null) return
    let cancelled = false
    const seq = ++rootResolveSeqRef.current
    const pinnedRoot = restored?.rootPinned === true && restored.root ? restored.root : null
    const requested = pinnedRoot ?? workingDir ?? restored?.root ?? info.primary_root
    const requestedWorkingDir = workingDir ?? null
    // A persisted folder that could not be opened is reported once the
    // pane has settled somewhere else (the chat's folder reports through
    // its own follow logic, so only a stored one is remembered here).
    const settled = (next: string) => {
      if (missingRootRef.current !== null && missingRootRef.current !== next) setMissingRoot(missingRootRef.current)
      missingRootRef.current = null
    }
    /* What the pane had comes back on the folder it settled on — the one
       asked for, or the primary folder when that could not be opened. The
       folder memory is read either way: a fallback that skipped it would
       save over every folder's open tabs on its first change. */
    const applyRestored = (next: string) => {
      if (!restored) {
        setTabs(withKeptEdits(next, EMPTY_TABS))
        dispatchTerminalWorkspace({ type: 'workspace-restored', state: createTerminalWorkspace(next) })
        return
      }
      // The pane's own state (view, options, terminal layout) comes back
      // whatever the folder; what was open comes back per folder. Saves
      // older than the per-folder memory hold one folder's tabs at the
      // top level: restored when that is the folder in front, and kept
      // under it otherwise, so the first save here does not drop them.
      const topLevel = { open: restored.open, active: restored.active, expanded: restored.expanded }
      const memory = parseRootMemory(restored.roots)
      rootMemoryRef.current =
        restored.root && restored.root !== next && recallRoot(memory, restored.root) === null
          ? rememberRoot(memory, restored.root, topLevel)
          : memory
      const slice =
        recallRoot(rootMemoryRef.current, next) ??
        (restored.root === next || (!restored.root && next === info.primary_root)
          ? topLevel
          : null)
      setTabs(withKeptEdits(next, slice !== null ? restoreTabs(slice.open, slice.active) : EMPTY_TABS))
      if (slice !== null) setExpanded(slice.expanded)
      setShowHidden(!(restored.hideDotfiles ?? false))
      if (isSideView(restored.sideView)) setSideTab(restored.sideView)
      if (restored.diffOptions) setDiffOptions({ ...DEFAULT_DIFF_OPTIONS, ...restored.diffOptions })
      if (restored.terminalOpen) setTerminalOpen(true)
      if (restored.gitOpen) setGitOpen(true)
      if (restored.gitTab) setGitTab(restored.gitTab)
      if (restored.terminalDock) setTerminalDock(restored.terminalDock)
      if (restored.terminalActive) setTerminalActive(true)
      setTerminalBottomSize(clampTerminalSize(restored.terminalBottomSize, TERMINAL_BOTTOM_DEFAULT_SIZE))
      setTerminalRightSize(clampTerminalSize(restored.terminalRightSize, TERMINAL_RIGHT_DEFAULT_SIZE))
      dispatchTerminalWorkspace({
        type: 'workspace-restored',
        state: restored.terminalWorkspace
          ? normalizeTerminalWorkspace(restored.terminalWorkspace, next)
          : createTerminalWorkspace(next),
      })
    }
    workspaceValidate(host, requested)
      .then(({ path: next }) => {
        if (cancelled || rootResolveSeqRef.current !== seq) return
        settled(next)
        if (requestedWorkingDir !== null) {
          acknowledgedWorkingDirRef.current =
            pinnedRoot !== null
              ? requestedWorkingDir
              : acknowledgeValidatedWorkingDirectory(
                  acknowledgedWorkingDirRef.current,
                  requestedWorkingDir,
                  workingDirRef.current,
                  true,
                )
        }
        setRoot(next)
        setRootPinned(pinnedRoot !== null)
        applyRestored(next)
      })
      .catch(() => {
        if (cancelled || rootResolveSeqRef.current !== seq) return
        if (pinnedRoot !== null && restored) {
          // The pinned folder is gone: resolve again the ordinary way.
          missingRootRef.current = pinnedRoot
          setRestored({ ...restored, rootPinned: undefined })
          return
        }
        if (requestedWorkingDir === null && requested !== info.primary_root) missingRootRef.current = requested
        settled(info.primary_root)
        setRoot(info.primary_root)
        applyRestored(info.primary_root)
      })
    return () => {
      cancelled = true
    }
  }, [host, info, restored, root, workingDir, withKeptEdits])

  // ── git status (gated on the resolved root) ──
  // Another folder's: what was asked before it is no longer wanted.
  const gitSeqRef = useRef(0)
  // An agent's changes come faster than a big repository's status is read.
  const readGit = useMemo(() => {
    if (root === null) return null
    // The next read can begin before this one is on screen.
    let last: GitState | null = null
    return inTurn(async () => {
      last = await gitChanges(host, root, last)
      return last
    })
  }, [host, root])
  const gitAskedRef = useRef(0)
  // `quiet` leaves the epoch alone: opening Source Control reads the status
  // again, and the tabs mounting with it have just loaded on their own.
  // `now` is for the Refresh button, see `Ask`.
  const refreshGit = useCallback(({ quiet = false, now = false }: { quiet?: boolean; now?: boolean } = {}): Promise<GitState | null> => {
    // A callback that outlived a root switch (an async action finishing
    // after the pane moved, e.g. a worktree merge) must not read the old
    // root, nor supersede the refresh of the root now in front.
    if (readGit === null || root !== rootRef.current) return Promise.resolve(null)
    const seq = gitSeqRef.current
    const asked = ++gitAskedRef.current
    // A failure that a newer read follows is not worth the list it would replace.
    const isShown = (failed: boolean) => gitSeqRef.current === seq && !(failed && gitAskedRef.current !== asked)
    // An unchanged status comes back as the object already held, so the
    // tree, the tabs and the launcher skip their redraw.
    return readGit({ now })
      .then((state) => {
        if (isShown(state.kind === 'error')) {
          setGit(state)
          if (scmActiveRef.current && !quiet) setGitEpoch((value) => value + 1)
        }
        return state
      })
      .catch((err: unknown) => {
        if (isShown(true)) {
          const message = errorMessage(err)
          setGit((previous) => (previous?.kind === 'error' && previous.message === message ? previous : { kind: 'error', message }))
          if (scmActiveRef.current && !quiet) setGitEpoch((value) => value + 1)
        }
        return null
      })
  }, [root, readGit])
  useEffect(() => {
    setGit(null)
    void refreshGit()
  }, [refreshGit])
  // A stage, a commit or a switch made outside the page (a terminal, an
  // agent) is no file change the watch reports: the worker's repository
  // feed says so instead. The Source Control tabs read again only when the
  // status did move.
  useEffect(() => {
    if (!root) return
    return watchGit(host, root, () => {
      const before = gitRef.current
      void refreshGit({ quiet: true }).then((state) => {
        if (state !== null && state !== before && scmActiveRef.current) setGitEpoch((value) => value + 1)
      })
    })
  }, [host, root, refreshGit])

  // Folders the page expands on its own (restored state, reveals) are
  // listed the same way a click would list them.
  useEffect(() => {
    if (tree === null) return
    for (const dir of expanded) {
      if (tree.kinds.get(dir) === 'dir') void ensureDir(dir)
    }
  }, [expanded, tree, ensureDir])

  const rootLabel = useMemo(() => root?.split('/').filter(Boolean).slice(-1)[0] ?? 'workspace', [root])
  const treeGitStatus = useMemo<readonly GitStatusEntry[]>(
    () => (git?.kind === 'ready' ? git.changes.map((change) => ({ path: change.path, status: change.status })) : []),
    [git],
  )
  const tabGitStatus = useMemo(
    () => new Map(git?.kind === 'ready' ? git.changes.map((change) => [change.path, change.status] as const) : []),
    [git],
  )

  // ── session turns ──
  const refreshSessionTurns = useCallback(() => {
    if (!conversationId) {
      sessionTurnsKeyRef.current = '[]'
      sessionTurnsShapeRef.current = ''
      setSessionTurns((previous) => (previous.length === 0 ? previous : []))
      return
    }
    const seq = ++sessionTurnsSeqRef.current
    void fetchSessionTurns(host, conversationId)
      .then((turns) => {
        if (sessionTurnsSeqRef.current !== seq) return
        // A read that finds the same list keeps the old one: a new array
        // would re-render the whole page on every change a turn records.
        const key = JSON.stringify(turns)
        if (key === sessionTurnsKeyRef.current) return
        sessionTurnsKeyRef.current = key
        // A turn that did not change keeps its object, so the Timeline's
        // memoized sections skip it.
        setSessionTurns((previous) => {
          const byId = new Map(previous.map((turn) => [turn.turn_id, turn]))
          return turns.map((turn) => {
            const old = byId.get(turn.turn_id)
            return old !== undefined && JSON.stringify(old) === JSON.stringify(turn) ? old : turn
          })
        })
        // A running turn keeps gaining files. The record a diff tab cached
        // before a file landed says the turn never touched it, and a disk
        // burst alone re-reads that same stale record; the list read on the
        // worker's word is what knows better. In the same batch as the
        // list: one render.
        const shape = turnsShape(turns)
        if (shape === sessionTurnsShapeRef.current) return
        sessionTurnsShapeRef.current = shape
        turnCache.clear()
        setDiskEpoch((value) => value + 1)
      })
      .catch(() => {})
  }, [conversationId, host, turnCache])
  // biome-ignore lint/correctness/useExhaustiveDependencies: turn boundaries are the refresh triggers
  useEffect(() => {
    refreshSessionTurns()
  }, [harnessTurn.active, harnessTurn.completedAtMs, harnessTurn.turnId, refreshSessionTurns])
  // Between the boundaries, the worker says when the history gained a
  // change (shell::turns::on-changed); the list is read then, never on a timer.
  useTurnsChanged(host, conversationId, paneScope, refreshSessionTurns)
  // A turn that completed may have become an older turn's "after" side.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the completion stamp is the trigger
  useEffect(() => {
    turnCache.clear()
    setDiskEpoch((value) => value + 1)
  }, [harnessTurn.completedAtMs, turnCache])
  const turnTitles = useMemo(
    () => new Map(sessionTurns.map((turn, index) => [turn.turn_id, turnTitle(turn, sessionTurns.length - index)] as const)),
    [sessionTurns],
  )

  // ── narrow panes ──
  // The panel, not the viewport, decides what fits: a shell page shares the
  // console with other panels. Below the same width the stylesheet treats as
  // narrow, the sidebar becomes an overlay, so it starts out of the way.
  const shownWidthRef = useRef(0)
  useEffect(() => {
    if (!frameEl) return
    const measure = () => {
      const { width } = frameEl.getBoundingClientRect()
      if (width > 0) shownWidthRef.current = width
      setNarrow(width <= NARROW_PX)
    }
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(frameEl)
    return () => observer.disconnect()
  }, [frameEl])
  const narrowRef = useRef(narrow)
  useEffect(() => {
    if (narrow && !narrowRef.current) setCollapsed(true)
    narrowRef.current = narrow
  }, [narrow])
  // A narrow page's sidebar and Git window lie over the editor, so over what
  // the chat opens in it too. Measured now: a page the chat just mounted has
  // not heard its width yet, and one behind another tab has none, so its last
  // one counts. Says whether the page is narrow.
  const uncoverEditor = useCallback((): boolean => {
    const width = frameEl?.getBoundingClientRect().width || shownWidthRef.current
    if (width === 0 || width > NARROW_PX) return false
    setCollapsed(true)
    setGitOpen(false)
    return true
  }, [frameEl])

  // ── tab verbs ──
  const showTab = useCallback((next: (state: TabsState) => TabsState) => {
    setTerminalActive(false)
    setTabs(next)
  }, [])

  const openFileTab = useCallback(
    (relPath: string, options: { pin?: boolean; line?: number; column?: number; endLine?: number } = {}) => {
      // Every file gets a tab of its own: opening the next one never closes
      // this one (no VS Code preview slot for files; diffs keep it).
      showTab((s) => openPinned(s, fileTarget(relPath)))
      // Counted for Go to file (⌘P): the files in use rank first there.
      if (rootRef.current !== null) recordFileUse(rootRef.current, relPath)
      if (options.line !== undefined) {
        const line = options.line
        setRevealLineRequest({
          path: relPath,
          line,
          column: options.column,
          endLine: options.endLine,
          seq: ++revealSeqRef.current,
        })
      }
    },
    [showTab],
  )

  const openDiffTab = useCallback(
    (relPath: string, source: DiffSource, pin = false) => {
      showTab((s) => (pin ? openPinned(s, diffTarget(relPath, source)) : openPreview(s, diffTarget(relPath, source))))
    },
    [showTab],
  )

  const activateTabId = useCallback((id: string) => showTab((s) => activateTab(s, id)), [showTab])
  const pinTabId = useCallback((id: string) => setTabs((s) => pinTab(s, id)), [])

  const dropFileCache = useCallback((path: string) => {
    objectUrlsRef.current.release(cacheRef.current.get(path)?.image)
    cacheRef.current.delete(path)
    setRevealLineRequest((pending) => pending?.path === path ? null : pending)
    setPreviewFileRequest((pending) => pending?.path === path ? null : pending)
  }, [])

  const closeTabIds = useCallback(
    async (ids: readonly string[]) => {
      if (ids.length === 0) return
      const closing = new Set(ids)
      const current = tabsRef.current
      const filePaths = current.tabs
        .filter((tab) => closing.has(tab.id) && tab.target.kind === 'file')
        .map((tab) => tab.target.path)
      const dirty = filePaths.filter((path) => dirtyPathsRef.current.has(path))
      if (
        dirty.length > 0 &&
        !(await confirm({
          title:
            dirty.length === 1
              ? `Discard unsaved changes to ${dirty[0]}?`
              : `Discard unsaved changes in ${dirty.length} files?`,
          description: "Your edits are lost. This can't be undone.",
          confirmLabel: 'Discard changes',
          tone: 'danger',
        }))
      ) {
        return
      }
      for (const path of filePaths) dropFileCache(path)
      for (const id of ids) {
        diffCacheRef.current.delete(id)
        historyRef.current = forgetPath(historyRef.current, id)
      }
      if (filePaths.length > 0) {
        setDirtyPaths((prev) => {
          const next = new Set(prev)
          for (const path of filePaths) next.delete(path)
          return next.size === prev.size ? prev : next
        })
      }
      setTabs((s) => {
        let next = s
        for (const id of ids) next = closeTab(next, id)
        return next
      })
      syncHistoryState()
    },
    [dropFileCache, syncHistoryState, confirm],
  )
  const closeTabId = useCallback((id: string) => closeTabIds([id]), [closeTabIds])

  // ── navigation history (over tab ids) ──
  useEffect(() => {
    if (!tabVisible || tabs.active === null) return
    if (navigatingRef.current) {
      navigatingRef.current = false
      return
    }
    historyRef.current = pushLocation(historyRef.current, { path: tabs.active })
    syncHistoryState()
  }, [tabs.active, tabVisible, syncHistoryState])
  const navigate = useCallback(
    (direction: -1 | 1) => {
      const step = direction === -1 ? goBack(historyRef.current) : goForward(historyRef.current)
      if (step.location === null) return
      const id = step.location.path
      if (!findTab(tabsRef.current, id)) {
        // The tab is gone: skip over it.
        historyRef.current = forgetPath(step.history, id)
        syncHistoryState()
        return
      }
      historyRef.current = step.history
      syncHistoryState()
      navigatingRef.current = true
      activateTabId(id)
    },
    [activateTabId, syncHistoryState],
  )

  // ── explorer verbs ──
  const revealFolder = useCallback(
    (relPath: string) => {
      setSideTab('files')
      setCollapsed(false)
      void ensurePath(relPath).finally(() => setReveal(relPath))
    },
    [ensurePath],
  )
  const onRevealed = useCallback(() => setReveal(null), [])
  // A scaffolded worker: show its folder and open its entry file, when they
  // live under the browsed root.
  const onWorkerCreated = useCallback(
    (result: ScaffoldResult) => {
      const currentRoot = rootRef.current
      if (!currentRoot) return
      const dir = relativeToRoot(result.directory, currentRoot)
      if (dir !== null) revealFolder(dir)
      const entry = entryFile(result.files.map((file) => file.path))
      const rel = entry === null ? null : relativeToRoot(entry, currentRoot)
      if (rel !== null) openFileTab(rel, { pin: true })
    },
    [revealFolder, openFileTab],
  )

  const onDirtyChange = useCallback((relPath: string, dirty: boolean) => {
    setDirtyPaths((prev) => {
      if (prev.has(relPath) === dirty) return prev
      const next = new Set(prev)
      if (dirty) next.add(relPath)
      else next.delete(relPath)
      return next
    })
    // Editing a preview tab pins it — replacing it would drop the edits.
    if (dirty) setTabs((s) => pinTab(s, fileTabId(relPath)))
  }, [])

  const openTerminalAt = useCallback(
    (dir: string) => {
      const currentRoot = rootRef.current
      if (!currentRoot) return
      const stamp = `${Date.now().toString(36)}`
      dispatchTerminalWorkspace({
        type: 'tab-created',
        tabId: `tab-dir-${stamp}`,
        paneId: `pane-dir-${stamp}`,
        root: joinPath(currentRoot, dir),
      })
      setTerminalOpen(true)
      if (terminalDock === 'editor') setTerminalActive(true)
    },
    [terminalDock],
  )

  /** A new terminal tab at the root with `command` typed into its shell. */
  const runInTerminal = useCallback(
    (command: string) => {
      const currentRoot = rootRef.current
      if (!currentRoot) return
      const stamp = `${Date.now().toString(36)}`
      const paneId = `pane-run-${stamp}`
      queueTerminalStartupCommand(paneId, command)
      dispatchTerminalWorkspace({ type: 'tab-created', tabId: `tab-run-${stamp}`, paneId, root: currentRoot })
      setTerminalOpen(true)
      if (terminalDock === 'editor') setTerminalActive(true)
    },
    [terminalDock],
  )

  const findInFolder = useCallback((dir: string) => {
    setSideTab('search')
    setCollapsed(false)
    setSearchRequest((previous) => ({ seq: (previous?.seq ?? 0) + 1, includeGlob: dir === '' ? '' : `${dir}/**` }))
  }, [])

  const compareFile = useCallback((relPath: string, ref = 'HEAD') => openDiffTab(relPath, { type: 'compare', ref }, true), [openDiffTab])

  const afterDiskChange = useCallback(() => {
    void refreshGit()
    setDiskEpoch((value) => value + 1)
  }, [refreshGit])

  // The explorer's verbs. Paths are root-relative; the tree is patched at
  // once so the row reflects the action before the watcher confirms it.
  const explorerActions = useMemo<ExplorerActions>(
    () => ({
      create: async (kind, rel) => {
        const currentRoot = rootRef.current
        if (!currentRoot) return
        const generation = rootGenerationRef.current
        await createEntry(host, currentRoot, kind, rel)
        // A root switch during the write: the entry landed on disk, but the
        // pane now shows another tree — refreshing or opening would talk to
        // the wrong root.
        if (rootGenerationRef.current !== generation || rootRef.current !== currentRoot) return
        applyTreeChanges([{ rel, kind: 'created', dir: kind === 'folder' }])
        afterDiskChange()
        if (kind === 'file') openFileTab(rel, { pin: true })
      },
      rename: async (from, to, isDir) => {
        const currentRoot = rootRef.current
        if (!currentRoot) return
        const generation = rootGenerationRef.current
        await renameEntry(host, currentRoot, from, to)
        if (rootGenerationRef.current !== generation || rootRef.current !== currentRoot) return
        // Open tabs and their drafts follow the file to its new name; a
        // revision tab, or a diff of fixed sides (a commit, two revisions, a
        // recorded change), stays: what it reads still has the old one.
        const affected = tabsRef.current.tabs.filter(
          (tab) =>
            (tab.target.kind === 'file' || (tab.target.kind === 'diff' && diffSourceFollowsDisk(tab.target.source))) &&
            isUnder(tab.target.path, from),
        )
        for (const tab of affected) {
          const renamed = isDir ? to + tab.target.path.slice(from.length) : to
          const target: TabTarget =
            tab.target.kind === 'diff' ? diffTarget(renamed, tab.target.source) : fileTarget(renamed)
          if (tab.target.kind === 'file') {
            const oldPath = tab.target.path
            const cached = cacheRef.current.get(oldPath)
            if (cached) {
              cacheRef.current.delete(oldPath)
              cacheRef.current.set(renamed, cached)
            }
            setDirtyPaths((prev) => {
              if (!prev.has(oldPath)) return prev
              const next = new Set(prev)
              next.delete(oldPath)
              next.add(renamed)
              return next
            })
          }
          diffCacheRef.current.delete(tab.id)
          historyRef.current = forgetPath(historyRef.current, tab.id)
          setTabs((s) => {
            const wasActive = s.active === tab.id
            const closed = closeTab(s, tab.id)
            const reopened = tab.pinned ? openPinned(closed, target) : openPreview(closed, target)
            return wasActive ? reopened : { ...reopened, active: s.active }
          })
        }
        syncHistoryState()
        applyTreeChanges([{ rel: from, kind: 'deleted', dir: isDir }])
        if (isDir) await reloadDir(dirname(to))
        else applyTreeChanges([{ rel: to, kind: 'created', dir: false }])
        afterDiskChange()
      },
      remove: async (rel, isDir, includeProtected) => {
        const currentRoot = rootRef.current
        if (!currentRoot) return
        const generation = rootGenerationRef.current
        await deleteEntry(host, currentRoot, rel, isDir, includeProtected)
        if (rootGenerationRef.current !== generation || rootRef.current !== currentRoot) return
        const affected = tabsRef.current.tabs.filter((tab) => tab.target.kind === 'file' && isUnder(tab.target.path, rel))
        if (affected.length > 0) closeTabIds(affected.map((tab) => tab.id))
        applyTreeChanges([{ rel, kind: 'deleted', dir: isDir }])
        afterDiskChange()
      },
      duplicate: async (rel) => {
        const currentRoot = rootRef.current
        if (!currentRoot) return
        const kinds = treeRef.current?.kinds
        const to = duplicateName(rel, (candidate) => kinds?.has(candidate) ?? false)
        await duplicateFile(host, currentRoot, rel, to)
        applyTreeChanges([{ rel: to, kind: 'created', dir: false }])
        afterDiskChange()
        openFileTab(to, { pin: true })
      },
      openTerminal: openTerminalAt,
      copyPath: (rel, absolute) => {
        const currentRoot = rootRef.current
        void copyText(absolute && currentRoot ? joinPath(currentRoot, rel) : rel)
      },
      compare: (rel) => compareFile(rel),
      findInFolder,
      newWorker: setNewWorkerBase,
      discard: (rel) => {
        const change = gitRef.current?.kind === 'ready' ? gitRef.current.changes.find((c) => c.path === rel) : undefined
        if (change) setPendingDiscard(change)
      },
      refresh: () => {
        refreshTree()
        afterDiskChange()
      },
    }),
    [
      host,
      applyTreeChanges,
      afterDiskChange,
      openFileTab,
      openTerminalAt,
      compareFile,
      findInFolder,
      refreshTree,
      reloadDir,
      closeTabIds,
      syncHistoryState,
    ],
  )

  const runDiscard = useCallback(
    async (change: GitChange) => {
      const currentRoot = rootRef.current
      if (!currentRoot) return
      const results = await gitDiscard(host, currentRoot, [change])
      const failure = results.find((result) => result.error !== null)
      if (failure) setTimelineNote(`discard failed: ${failure.error}`)
      dropFileCache(change.path)
      setFileBump((value) => value + 1)
      afterDiskChange()
    },
    [host, afterDiskChange, dropFileCache],
  )

  // ── source control ──
  const scmActive = sideTab === 'scm'
  scmActiveRef.current = scmActive
  // The Commit tab derives from the page's own git status rather than
  // reading git again; its actions refresh it through afterDiskChange.
  const scm = useSourceControl(host, root, gitEpoch, scmActive, afterDiskChange, { git, refresh: refreshGit })
  const compareOpen = tabs.tabs.some((tab) => tab.target.kind === 'diff' && tab.target.source.type === 'compare')
  const compareRefs = useCompareRefs(host, root, compareOpen)

  // ── timeline ──
  const afterRevert = useCallback(() => {
    refreshTree()
    refreshSessionTurns()
    turnCache.clear()
    setFileBump((value) => value + 1)
    afterDiskChange()
  }, [refreshTree, refreshSessionTurns, turnCache, afterDiskChange])

  const revertTurnFiles = useCallback(
    async (turnId: string, paths?: readonly string[]) => {
      if (!conversationId || reverting !== null) return
      if (!(await confirmDiscardAllEdits())) return
      setReverting(turnId)
      setTimelineNote(null)
      try {
        const result = await revertTurn(host, conversationId, turnId, paths)
        setTimelineNote(describeRevert(result))
      } catch (error: unknown) {
        setTimelineNote(`revert failed: ${errorMessage(error)}`)
      } finally {
        setReverting(null)
        // Reverted files may be open: drop their buffers so the reload
        // shows the restored body instead of the draft.
        if (paths === undefined) {
          objectUrlsRef.current.releaseAll()
          cacheRef.current.clear()
        } else {
          for (const path of paths) {
            const rel = relativeToRoot(path, rootRef.current ?? '')
            if (rel !== null) dropFileCache(rel)
          }
        }
        setDirtyPaths((previous) => (previous.size === 0 ? previous : new Set()))
        afterRevert()
      }
    },
    [conversationId, reverting, confirmDiscardAllEdits, host, afterRevert, dropFileCache],
  )

  // ── diff tab loading (the active diff only; others keep what they had) ──
  const activeDiffId = activeDiff !== null ? tabIdFor(activeDiff) : null
  const readActiveDiff = useMemo(
    () =>
      activeDiff === null || root === null
        ? null
        : inTurn(() => loadDiffContents(host, root, activeDiff.path, activeDiff.source, turnCache, isProtected)),
    [host, root, activeDiff, turnCache, isProtected],
  )
  useEffect(() => {
    if (activeDiff === null || activeDiffId === null || root === null || readActiveDiff === null) return
    const entry = diffCacheRef.current.get(activeDiffId)
    const stale = entry === undefined || (entry.epoch !== diskEpoch && diffSourceFollowsDisk(activeDiff.source))
    if (!stale) return
    const previous = entry?.state
    diffCacheRef.current.set(activeDiffId, {
      epoch: diskEpoch,
      shown: entry?.shown ?? -1,
      state: previous?.phase === 'ready' ? previous : { phase: 'loading' },
    })
    // A diff on screen stays there while it re-reads: only a first load, or
    // a retry after an error, has something new to show meanwhile.
    if (previous?.phase !== 'ready') setDiffVersion((value) => value + 1)
    const generation = rootGenerationRef.current
    void readActiveDiff()
      .then<DiffTabState>((contents) => ({ phase: 'ready', contents }))
      .catch<DiffTabState>((error: unknown) => ({ phase: 'error', message: errorMessage(error) }))
      .then((state) => {
        if (rootGenerationRef.current !== generation || rootRef.current !== root) return
        const current = diffCacheRef.current.get(activeDiffId)
        // One that newer changes overtook still counts, until a newer one is there.
        if (current === undefined || current.shown > diskEpoch) return
        // Except a failure: the newer one may well have the diff.
        if (state.phase === 'error' && current.epoch !== diskEpoch) return
        current.shown = diskEpoch
        // The same two sides read back (a burst elsewhere): nothing to redraw.
        if (current.state.phase === 'ready' && state.phase === 'ready' && sameDiffContents(current.state.contents, state.contents)) {
          return
        }
        current.state = state
        setDiffVersion((value) => value + 1)
      })
  }, [activeDiff, activeDiffId, root, diskEpoch, readActiveDiff])
  // biome-ignore lint/correctness/useExhaustiveDependencies: diffVersion is the cache's change signal
  const activeDiffState: DiffTabState = useMemo(
    () => (activeDiffId !== null ? diffCacheRef.current.get(activeDiffId)?.state : undefined) ?? { phase: 'loading' },
    [activeDiffId, diffVersion],
  )
  const reloadActiveDiff = useCallback(() => {
    if (activeDiffId === null) return
    diffCacheRef.current.delete(activeDiffId)
    setDiskEpoch((value) => value + 1)
  }, [activeDiffId])

  const diffActions = useMemo<DiffTabActions>(() => {
    if (activeDiff === null) return {}
    const path = activeDiff.path
    const source = activeDiff.source
    const openFile = (rel: string, line?: number) => openFileTab(rel, { pin: true, line })
    switch (source.type) {
      case 'uncommitted':
      case 'unstaged': {
        // Rolling back one file from its diff goes through the page's own
        // confirmation, the same as the explorer's discard.
        const change = gitRef.current?.kind === 'ready' ? gitRef.current.changes.find((c) => c.path === path) : undefined
        return { openFile, discard: change ? () => setPendingDiscard(change) : undefined }
      }
      case 'staged':
      case 'revision':
        return { openFile }
      case 'turn':
        return {
          openFile,
          revert: () => {
            const abs = rootRef.current ? joinPath(rootRef.current, path) : path
            void revertTurnFiles(source.turnId, [abs])
          },
        }
      case 'compare':
        return {
          // A file outside the IDE's folder (`../…`) has no tab of its own here.
          ...(path.startsWith('../') ? {} : { openFile }),
          changeRef: (ref) => {
            const trimmed = ref.trim()
            if (trimmed === '' || trimmed === source.ref) return
            setTabs((s) => {
              const fromId = tabIdFor(activeDiff)
              const pinned = findTab(s, fromId)?.pinned ?? true
              const closed = closeTab(s, fromId)
              const target = diffTarget(path, { type: 'compare', ref: trimmed })
              return pinned ? openPinned(closed, target) : openPreview(closed, target)
            })
          },
        }
      case 'change':
        return { openFile }
      case 'commit':
        // A file outside the IDE's folder has a diff but no editor tab.
        return path.startsWith('../') ? {} : { openFile }
    }
  }, [activeDiff, openFileTab, revertTurnFiles])

  // ── live updates: the watched root streams every change here ──
  // The worker runs a system-level watch on the browsed root for this
  // observer (`shell::on-changed`): agent writes, shell::exec side effects and
  // outside-the-engine edits all land. A burst patches the tree, reloads
  // the active file when it was the one written (a clean buffer follows
  // the disk, a dirty one keeps the user's edits), and refreshes git and
  // the diff tabs. Bursts coalesce worker-side and again briefly here.
  const liveTimerRef = useRef<number | null>(null)
  const changedAbsRef = useRef<Map<string, string>>(new Map())
  const changedDirsRef = useRef<Set<string>>(new Set())
  // Whether the burst touched a path git tracks: build output alone (target/,
  // dist/) cannot change `git status`.
  const changedTrackedRef = useRef(false)
  // Absolute paths the bursts wrote since the turn summary last looked: it
  // reads those files again, and keeps every other row's totals.
  const summaryWritesRef = useRef(new Set<string>())

  const reloadActiveFile = useCallback(() => {
    const currentRoot = rootRef.current
    const generation = rootGenerationRef.current
    const active = activeTabOf(tabsRef.current)
    if (!currentRoot || !active || active.target.kind !== 'file') return
    const path = active.target.path
    const cached = cacheRef.current.get(path)
    // An image preview follows the disk through its own render path; a
    // windowed read has no whole body to refresh.
    if (cached?.image || cached?.window) return
    const absPath = joinPath(currentRoot, path)
    if (!changedAbsRef.current.has(absPath)) return
    coderReadFile(host, absPath, { maxOutputBytes: EDITOR_FULL_READ_BUDGET })
      .then((out) => {
        if (rootGenerationRef.current !== generation || rootRef.current !== currentRoot) return
        const entry = cacheRef.current.get(path)
        if (!entry) return
        if (!refreshCleanEditorCacheEntry(entry, out.content ?? '', out.revision ?? undefined)) return
        setFileBump((n) => n + 1)
      })
      .catch(() => {
        // A deleted-then-read race resolves through the next tree refresh.
      })
  }, [host])

  useWorkspaceChanges(host, root, (event) => {
    if (rootTransitionRef.current) return
    if (event.root !== rootRef.current) return
    const eventAbs = joinPath(event.root, event.path)
    changedAbsRef.current.set(eventAbs, event.kind)
    if (event.dir === true) changedDirsRef.current.add(eventAbs)
    if (event.ignored !== true) changedTrackedRef.current = true
    if (liveTimerRef.current !== null) return
    const generation = rootGenerationRef.current
    liveTimerRef.current = window.setTimeout(() => {
      liveTimerRef.current = null
      if (rootGenerationRef.current !== generation) return
      reloadActiveFile()
      const changed = changedAbsRef.current
      changedAbsRef.current = new Map()
      const changedDirs = changedDirsRef.current
      changedDirsRef.current = new Set()
      const currentRoot = rootRef.current
      if (currentRoot === null) return
      const prefix = currentRoot.endsWith('/') ? currentRoot : `${currentRoot}/`
      const treeChanges: TreeChange[] = []
      for (const [abs, rawKind] of changed) {
        if (!abs.startsWith(prefix)) continue
        treeChanges.push({ rel: abs.slice(prefix.length), kind: rawKind, dir: changedDirs.has(abs) })
      }
      applyTreeChanges(treeChanges)
      const openFiles = new Set(tabsRef.current.tabs.filter((tab) => tab.target.kind === 'file').map((tab) => tab.target.path))
      setMissingPaths((prev) => missingAfterChanges(prev, treeChanges, openFiles))
      // A file tab in the background shows the disk when it comes forward:
      // its clean buffer goes. A dirty one keeps the user's edits, and a
      // deleted file's keeps the body a save would put back.
      const active = activeTabOf(tabsRef.current)
      for (const change of treeChanges) {
        const entry = cacheRef.current.get(change.rel)
        if (entry === undefined || change.kind === 'deleted' || entry.draft !== entry.savedContent) continue
        if (active?.target.kind === 'file' && active.target.path === change.rel) continue
        objectUrlsRef.current.release(entry.image)
        cacheRef.current.delete(change.rel)
      }
      // Recorded ahead of the early return below: a turn file under an
      // ignored path is read again on the next pass, not held stale.
      for (const abs of changed.keys()) summaryWritesRef.current.add(abs)
      const tracked = changedTrackedRef.current
      changedTrackedRef.current = false
      if (!tracked) {
        // Ignored files only: no git refresh, but an open tab on one of
        // them still follows the disk.
        const open = new Set(tabsRef.current.tabs.map((tab) => tab.target.path))
        if (!treeChanges.some((change) => open.has(change.rel))) return
      }
      if (tracked) afterDiskChange()
      else setDiskEpoch((value) => value + 1)
    }, LIVE_COALESCE_MS)
  }, paneScope)

  // ── files gone from disk ──
  // The tabs that came back with the folder are probed once, so a file
  // deleted while the console was away shows as gone before it is opened;
  // a closed tab drops its mark; the editor reports what its own read found.
  useEffect(() => {
    if (root === null) return
    const generation = rootGenerationRef.current
    const paths = tabsRef.current.tabs.filter((tab) => tab.target.kind === 'file').map((tab) => tab.target.path)
    if (paths.length === 0) return
    let cancelled = false
    coderStatFiles(
      host,
      paths.map((rel) => joinPath(root, rel)),
    )
      .then((results) => {
        if (cancelled || rootGenerationRef.current !== generation || rootRef.current !== root) return
        const gone = missingFromStats(results, root)
        if (gone.length > 0) setMissingPaths((prev) => withMissingPaths(prev, gone))
      })
      .catch(() => {
        // The editor's own read reports on the file when it is opened.
      })
    return () => {
      cancelled = true
    }
  }, [host, root])
  useEffect(() => {
    const openFiles = new Set(tabs.tabs.filter((tab) => tab.target.kind === 'file').map((tab) => tab.target.path))
    setMissingPaths((prev) => pruneMissing(prev, openFiles))
    // A preview replaced in place, or a compare tab moved to another ref,
    // never went through closeTabIds: what they held goes here.
    for (const [path, entry] of cacheRef.current) {
      if (openFiles.has(path)) continue
      objectUrlsRef.current.release(entry.image)
      cacheRef.current.delete(path)
    }
    const openIds = new Set(tabs.tabs.map((tab) => tab.id))
    for (const id of diffCacheRef.current.keys()) {
      if (!openIds.has(id)) diffCacheRef.current.delete(id)
    }
    for (const id of diffPlacesRef.current.keys()) {
      if (!openIds.has(id)) diffPlacesRef.current.delete(id)
    }
    for (const id of revisionCacheRef.current.keys()) {
      if (!openIds.has(id)) revisionCacheRef.current.delete(id)
    }
  }, [tabs])
  const onFileMissing = useCallback((relPath: string, gone: boolean) => {
    setMissingPaths((prev) => withMissing(prev, relPath, gone))
  }, [])
  useEffect(
    () => () => {
      if (liveTimerRef.current !== null) window.clearTimeout(liveTimerRef.current)
    },
    [],
  )

  // ── persistence: any state change after boot writes (debounced) ──
  const saver = useMemo(() => createTabUiStateSaver(host, paneKey), [host, paneKey])
  useEffect(() => () => saver.dispose(), [saver])
  const bootedRef = useRef(false)
  useEffect(() => {
    if (root === null) return
    if (!bootedRef.current) {
      // The first pass after restore replays state we just loaded.
      bootedRef.current = true
      return
    }
    const slice = { open: persistedTabs(tabs), active: tabs.active, expanded }
    const memory = rememberRoot(rootMemoryRef.current, root, slice)
    rootMemoryRef.current = memory
    saver.save({
      root,
      rootPinned: rootPinned || undefined,
      roots: serializeRootMemory(memory),
      open: slice.open,
      active: slice.active,
      expanded,
      hideDotfiles: showHidden ? undefined : true,
      sideView: sideTab,
      diffOptions,
      terminalOpen,
      terminalDock,
      terminalActive,
      terminalBottomSize,
      terminalRightSize,
      terminalWorkspace,
      gitOpen: gitOpen || undefined,
      gitTab,
    })
  }, [
    saver,
    root,
    rootPinned,
    tabs,
    expanded,
    showHidden,
    sideTab,
    diffOptions,
    terminalOpen,
    terminalDock,
    terminalActive,
    terminalBottomSize,
    terminalRightSize,
    terminalWorkspace,
    gitOpen,
    gitTab,
  ])

  // ── root changes ──
  const changeRoot = useCallback(
    (nextRoot: string, onResolved?: (outcome: RootChangeOutcome, path?: string, error?: unknown) => void): boolean => {
      const resolveSeq = ++rootResolveSeqRef.current
      void validateRootTarget(
        () => workspaceValidate(host, nextRoot),
        () => rootResolveSeqRef.current === resolveSeq,
      ).then(async (result) => {
        if (result.outcome !== 'validated') {
          onResolved?.(result.outcome, undefined, result.outcome === 'failed' ? result.error : undefined)
          if (result.outcome === 'failed') setRootChangeSettledEpoch((epoch) => epoch + 1)
          return
        }
        if (result.path === rootRef.current) {
          refreshTree()
          void refreshGit()
          onResolved?.('validated', result.path)
          setRootChangeSettledEpoch((epoch) => epoch + 1)
          return
        }
        // Validation can take long enough for a draft to begin. Confirm at
        // commit time so the validated transition cannot discard newer work.
        if (!(await confirmDiscardAllEdits())) {
          onResolved?.('declined')
          setRootChangeSettledEpoch((epoch) => epoch + 1)
          return
        }
        if (rootResolveSeqRef.current !== resolveSeq) {
          onResolved?.('superseded')
          return
        }
        const path = result.path
        rootTransitionRef.current = true
        rootGenerationRef.current += 1
        gitSeqRef.current += 1
        prefetcher.reset()
        if (liveTimerRef.current !== null) window.clearTimeout(liveTimerRef.current)
        liveTimerRef.current = null
        changedAbsRef.current = new Map()
        changedDirsRef.current = new Set()
        changedTrackedRef.current = false
        objectUrlsRef.current.releaseAll()
        cacheRef.current.clear()
        diffCacheRef.current.clear()
        diffPlacesRef.current.clear()
        revisionCacheRef.current.clear()
        setRevealLineRequest(null)
        setPreviewFileRequest(null)
        historyRef.current = EMPTY_HISTORY
        setHistoryState({ back: false, forward: false })
        // The folder being left keeps what was open in it; the one being
        // entered gets back what it had.
        const previousRoot = rootRef.current
        if (previousRoot !== null) {
          rootMemoryRef.current = rememberRoot(rootMemoryRef.current, previousRoot, {
            open: persistedTabs(tabsRef.current),
            active: tabsRef.current.active,
            expanded: expandedRef.current,
          })
        }
        const recalled = recallRoot(rootMemoryRef.current, path)
        setMissingPaths(NO_MISSING)
        // What was left unsaved there when the page last unmounted comes
        // back with it (and the dirty marks are that folder's, or none).
        setTabs(withKeptEdits(path, recalled !== null ? restoreTabs(recalled.open, recalled.active) : EMPTY_TABS))
        setExpanded(recalled?.expanded ?? [])
        setBrowsePath(null)
        setGit(null)
        // Keep event filtering coherent until React renders the new root.
        rootRef.current = path
        setRoot(path)
        rootTransitionRef.current = false
        onResolved?.('validated', path)
        setRootChangeSettledEpoch((epoch) => epoch + 1)
      })
      return true
    },
    [confirmDiscardAllEdits, host, refreshGit, refreshTree, withKeptEdits],
  )

  /** The same for something opened from the chat: a newer opening ends it. */
  const changeRootToOpen = useCallback<typeof changeRoot>(
    (nextRoot, onResolved) => {
      const accepted = changeRoot(nextRoot, onResolved)
      openingResolveSeqRef.current = rootResolveSeqRef.current
      return accepted
    },
    [changeRoot],
  )

  // ── follow the chat's working directory ──
  // Picking another folder in chat re-roots the explorer, and a folder
  // picked here is handed to the chat (`changeManualRoot`), so a pane beside
  // a chat and that chat stay on one folder. When the chat cannot take the
  // pick (no chat beside, or one that is not mounted), the pick still
  // sticks here until the chat's folder moves again.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the retry epoch re-arms the follow
  useEffect(() => {
    const next = workingDir ?? null
    if (next === null) {
      acknowledgedWorkingDirRef.current = null
      workingDirFollowPendingRef.current = null
      workingDirRetryRef.current = { path: null, failures: 0 }
      setWorkingDirError(null)
      if (workingDirRetryTimerRef.current !== null) {
        window.clearTimeout(workingDirRetryTimerRef.current)
        workingDirRetryTimerRef.current = null
      }
      return
    }
    if (workingDirRetryRef.current.path !== next) {
      workingDirRetryRef.current = { path: next, failures: 0 }
      setWorkingDirError(null)
      if (workingDirRetryTimerRef.current !== null) {
        window.clearTimeout(workingDirRetryTimerRef.current)
        workingDirRetryTimerRef.current = null
      }
    }
    if (
      root === null ||
      // A render older than a move already under way: the next one decides.
      root !== rootRef.current ||
      manualRootActiveRequestRef.current !== null ||
      !workingDirectoryNeedsFollow(next, acknowledgedWorkingDirRef.current) ||
      workingDirFollowPendingRef.current?.path === next
    ) {
      return
    }
    const request = ++workingDirFollowRequestSeqRef.current
    workingDirFollowPendingRef.current = { path: next, request }
    setPendingRoot(next)
    const accepted = changeRoot(next, (outcome, _path, error) => {
      if (workingDirFollowPendingRef.current?.request !== request) return
      workingDirFollowPendingRef.current = null
      setPendingRoot(null)
      if (outcome === 'validated') {
        setRootPinned(false)
        acknowledgedWorkingDirRef.current = acknowledgeValidatedWorkingDirectory(
          acknowledgedWorkingDirRef.current,
          next,
          workingDirRef.current,
          true,
        )
        workingDirRetryRef.current = { path: next, failures: 0 }
        setWorkingDirError(null)
      } else if (outcome === 'failed' && workingDirRef.current === next) {
        const retry = workingDirRetryRef.current
        const delay = workingDirectoryFollowRetryDelay(retry.failures, error)
        retry.failures += 1
        if (delay !== null && workingDirRetryTimerRef.current === null) {
          workingDirRetryTimerRef.current = window.setTimeout(() => {
            workingDirRetryTimerRef.current = null
            setWorkingDirRetryEpoch((epoch) => epoch + 1)
          }, delay)
        } else if (delay === null) {
          acknowledgedWorkingDirRef.current = acknowledgeUnavailableWorkingDirectory(
            acknowledgedWorkingDirRef.current,
            next,
            workingDirRef.current,
          )
          setWorkingDirError(workingDirectoryRetryMessage(next, 'failed', delay))
        }
      } else if (outcome === 'declined' && workingDirRef.current === next) {
        setWorkingDirError(workingDirectoryRetryMessage(next, 'declined', null))
      }
    })
    if (!accepted && workingDirFollowPendingRef.current?.request === request) {
      workingDirFollowPendingRef.current = null
      setPendingRoot(null)
    }
  }, [workingDir, root, changeRoot, workingDirRetryEpoch])
  // The discard confirm reads the edits through a ref, so saving them does
  // not re-run the follow by itself: a follow paused over them resumes here.
  useEffect(() => {
    if (dirtyPaths.size === 0) setWorkingDirRetryEpoch((epoch) => epoch + 1)
  }, [dirtyPaths])
  useEffect(
    () => () => {
      if (workingDirRetryTimerRef.current !== null) window.clearTimeout(workingDirRetryTimerRef.current)
    },
    [],
  )

  /** A folder named in the chat that the worker still looks at. */
  const forgetFolderRef = useRef(() => {})
  const changeManualRoot = useCallback(
    (nextRoot: string, onDone?: (outcome: SwitchOutcome) => void, handToChat = true) => {
      // The person's own choice is the newer one.
      forgetFolderRef.current()
      const chatDir = workingDirRef.current
      // Suppress both a scheduled retry and an in-flight chat result before the
      // manual validation starts. changeRoot's new sequence supersedes the latter.
      const request = ++manualRootRequestSeqRef.current
      manualRootActiveRequestRef.current = request
      workingDirFollowPendingRef.current = null
      setWorkingDirError(null)
      if (workingDirRetryTimerRef.current !== null) {
        window.clearTimeout(workingDirRetryTimerRef.current)
        workingDirRetryTimerRef.current = null
      }
      setPendingRoot(nextRoot)
      const accepted = changeRoot(nextRoot, (outcome, validatedPath) => {
        const moved = outcome === 'validated'
        if (!ownsRequestToken(manualRootActiveRequestRef.current, request)) {
          onDone?.({ moved, chatDir: workingDirRef.current })
          return
        }
        manualRootActiveRequestRef.current = null
        setPendingRoot(null)
        if (outcome === 'validated') setRootPinned(true)
        if (outcome === 'validated' && !handToChat) {
          // A move that leaves the chat where it is (the Worktrees view
          // taking the IDE alone out of a folder).
          onDone?.({ moved, chatDir: workingDirRef.current })
        } else if (outcome === 'validated' && workingDirRef.current === chatDir) {
          // The chat follows the pick: hand it the validated folder, and
          // acknowledge it up front so the chat echoing the same folder
          // back does not re-root the pane a second time. A chat that
          // cannot take it (none beside, or not mounted) leaves the pick
          // pinned here, as before.
          const sessionId = conversationIdRef.current
          const handedToChat =
            validatedPath !== undefined &&
            validatedPath !== chatDir &&
            sessionId !== null &&
            sessionId !== undefined &&
            ((host as WorkingDirectoryHost).chat?.requestWorkingDirectoryChange?.({
              sessionId,
              path: validatedPath,
            }) ??
              false)
          const settled = handedToChat && validatedPath !== undefined ? validatedPath : chatDir
          acknowledgedWorkingDirRef.current = settled
          workingDirRetryRef.current = { path: settled, failures: 0 }
          onDone?.({ moved, chatDir: settled })
        } else {
          // Validation failure or a declined discard releases the unchanged chat
          // directory to follow again.
          setWorkingDirRetryEpoch((epoch) => epoch + 1)
          onDone?.({ moved, chatDir: workingDirRef.current })
        }
      })
      if (accepted) return
      onDone?.({ moved: false, chatDir: workingDirRef.current })
      setPendingRoot(null)
      if (ownsRequestToken(manualRootActiveRequestRef.current, request)) {
        manualRootActiveRequestRef.current = null
        setWorkingDirRetryEpoch((epoch) => epoch + 1)
      }
    },
    [changeRoot, host],
  )
  // The Worktrees view's handle on this page. Its operations outlive the
  // render, and the view, that started them, so it reads everything at call
  // time; once the page is gone it moves nothing.
  const changeManualRootRef = useRef(changeManualRoot)
  changeManualRootRef.current = changeManualRoot
  const afterDiskChangeRef = useRef(afterDiskChange)
  afterDiskChangeRef.current = afterDiskChange
  const turnActiveRef = useRef(harnessTurn.active)
  turnActiveRef.current = harnessTurn.active
  const worktreesPage = useMemo<WorktreesPage>(
    () => ({
      mounted: () => mountedRef.current,
      root: () => rootRef.current,
      chatDir: () => workingDirRef.current,
      sessionId: () => conversationIdRef.current ?? null,
      unsaved: () => {
        const current = rootRef.current
        return current === null ? [] : [...dirtyPathsRef.current].map((rel) => joinPath(current, rel))
      },
      turnActive: () => turnActiveRef.current,
      changed: () => afterDiskChangeRef.current(),
      moveIde: (path, handToChat) =>
        mountedRef.current
          ? new Promise<SwitchOutcome>((resolve) => changeManualRootRef.current(path, resolve, handToChat))
          : Promise.resolve({ moved: false, chatDir: workingDirRef.current }),
      moveChat: (path) => {
        const sessionId = conversationIdRef.current
        if (!mountedRef.current || sessionId === null || sessionId === undefined) return false
        const left = workingDirRef.current
        const taken = (host as WorkingDirectoryHost).chat?.requestWorkingDirectoryChange?.({ sessionId, path }) ?? false
        if (!taken) return false
        // A follow still heading into the folder the chat leaves is dropped.
        if (workingDirFollowPendingRef.current !== null) {
          workingDirFollowPendingRef.current = null
          rootResolveSeqRef.current += 1
          setPendingRoot(null)
        }
        setWorkingDirError(null)
        // An IDE pinned elsewhere stays put rather than follow the chat; one
        // whose follow was paused picks up the chat's new folder instead.
        if (acknowledgedWorkingDirRef.current === left) {
          acknowledgedWorkingDirRef.current = path
          workingDirRetryRef.current = { path, failures: 0 }
        }
        return true
      },
    }),
    [host],
  )
  useEffect(() => registerWorktreesPage(worktreesPage), [worktreesPage])

  // ── open request ──
  // The chat's "open in shell" arrives as panel context (parseShellPanelContext
  // below). The request is captured immediately, then applied once the root
  // has resolved — re-rooting to the file's own folder when it lives outside
  // the browsed one; the effect refires on the new root and opens it.
  const pendingOpenRef = useRef<{ abs: string; line?: number; endLine?: number; column?: number } | null>(null)
  const pendingOpenCaptureSeqRef = useRef(0)
  const pendingOpenRequestSeqRef = useRef(0)
  const pendingOpenRootRequestRef = useRef<{ target: string; token: ScopedRequestToken } | null>(null)
  const pendingOpenWaitingForRetryRef = useRef(false)
  const pendingOpenRetryRef = useRef(0)
  const pendingOpenRetryTimerRef = useRef<number | null>(null)
  const [pendingOpenError, setPendingOpenError] = useState<string | null>(null)
  const [openBump, setOpenBump] = useState(0)
  /** A newer opening takes the place of one that still waits for its folder. */
  const dropPendingOpen = useCallback(() => {
    // Only that one's folder: the pane may be following the chat to another.
    if (rootRef.current !== null && openingResolveSeqRef.current === rootResolveSeqRef.current) rootResolveSeqRef.current += 1
    pendingOpenCaptureSeqRef.current += 1
    pendingOpenRef.current = null
    pendingOpenRootRequestRef.current = null
    pendingOpenWaitingForRetryRef.current = false
    pendingOpenRetryRef.current = 0
    setPendingOpenError(null)
    if (pendingOpenRetryTimerRef.current !== null) {
      window.clearTimeout(pendingOpenRetryTimerRef.current)
      pendingOpenRetryTimerRef.current = null
    }
  }, [])
  const requestOpen = useCallback(
    (abs: string, line?: number, endLine?: number, column?: number) => {
      dropPendingOpen()
      if (rootRef.current !== null) rootResolveSeqRef.current += 1
      pendingOpenRef.current = { abs, line, endLine, column }
      setOpenBump((n) => n + 1)
    },
    [dropPendingOpen],
  )
  // biome-ignore lint/correctness/useExhaustiveDependencies: openBump and rootChangeSettledEpoch re-run the pending open
  useEffect(() => {
    const pending = pendingOpenRef.current
    if (pending === null || root === null) return
    const prefix = root.endsWith('/') ? root : `${root}/`
    if (pending.abs.startsWith(prefix)) {
      pendingOpenCaptureSeqRef.current += 1
      pendingOpenRef.current = null
      pendingOpenRootRequestRef.current = null
      pendingOpenWaitingForRetryRef.current = false
      pendingOpenRetryRef.current = 0
      setPendingOpenError(null)
      openFileTab(pending.abs.slice(prefix.length), { pin: true, line: pending.line, endLine: pending.endLine, column: pending.column })
    } else if (pending.abs !== root) {
      const target = deepLinkRootTarget(pending.abs, workingDirRef.current)
      if (pendingOpenWaitingForRetryRef.current || pendingOpenRootRequestRef.current?.target === target) return
      const requestToken: ScopedRequestToken = {
        scope: pendingOpenCaptureSeqRef.current,
        request: ++pendingOpenRequestSeqRef.current,
      }
      pendingOpenRootRequestRef.current = { target, token: requestToken }
      const accepted = changeRootToOpen(target, (outcome, validatedRoot) => {
        if (
          !ownsScopedRequestToken(pendingOpenCaptureSeqRef.current, pendingOpenRootRequestRef.current?.token ?? null, requestToken)
        ) {
          return
        }
        pendingOpenRootRequestRef.current = null
        if (outcome === 'validated') {
          pendingOpenWaitingForRetryRef.current = false
          if (validatedRoot !== undefined && pendingOpenRef.current) {
            pendingOpenRef.current = {
              ...pendingOpenRef.current,
              abs: rebasePathAfterValidation(pending.abs, target, validatedRoot),
            }
          }
          pendingOpenRetryRef.current = 0
          setPendingOpenError(null)
          return
        }
        if (outcome === 'failed') {
          const delay = rootValidationRetryDelay(pendingOpenRetryRef.current)
          pendingOpenRetryRef.current += 1
          if (delay !== null && pendingOpenRetryTimerRef.current === null) {
            pendingOpenWaitingForRetryRef.current = true
            pendingOpenRetryTimerRef.current = window.setTimeout(() => {
              if (pendingOpenCaptureSeqRef.current !== requestToken.scope) return
              pendingOpenRetryTimerRef.current = null
              pendingOpenWaitingForRetryRef.current = false
              setOpenBump((bump) => bump + 1)
            }, delay)
          } else if (delay === null) {
            pendingOpenWaitingForRetryRef.current = true
            setPendingOpenError(`could not validate the folder for ${pending.abs}`)
          }
        } else if (outcome === 'declined') {
          pendingOpenWaitingForRetryRef.current = true
          setPendingOpenError(`open paused for ${pending.abs}`)
        }
        // A superseding root request will change root or report its own error;
        // the pending absolute path stays intact and is reconsidered afterward.
      })
      if (
        !accepted &&
        ownsScopedRequestToken(pendingOpenCaptureSeqRef.current, pendingOpenRootRequestRef.current?.token ?? null, requestToken)
      ) {
        pendingOpenRootRequestRef.current = null
      }
    }
  }, [root, openBump, changeRootToOpen, rootChangeSettledEpoch, openFileTab])
  useEffect(
    () => () => {
      if (pendingOpenRetryTimerRef.current !== null) window.clearTimeout(pendingOpenRetryTimerRef.current)
    },
    [],
  )

  // ── panel context from other surfaces ──
  const openContextFile = useCallback(
    (path: string, line?: number, endLine?: number, column?: number): boolean => {
      if (root === null || frameEl === null) return false
      setSideTab('files')
      if (!uncoverEditor()) setCollapsed(false)
      if (!path.startsWith('/')) {
        dropPendingOpen()
        openFileTab(path, { pin: true, line, endLine, column })
        return true
      }
      // Reuse the validated deep-link pipeline for contextual panel
      // requests. It safely re-roots when the file lives outside the current
      // workspace and preserves the same retry/error behavior.
      requestOpen(path, line, endLine, column)
      return true
    },
    [root, frameEl, openFileTab, requestOpen, dropPendingOpen, uncoverEditor],
  )

  // "Add to Chat" (⌘L): the selection's `#file(path:from-to)` reference goes
  // to THE chat, the console's own, beside this pane: the one chat open in
  // the workspace, or a new chat column to the right of the IDE when there
  // is none. With several chats open the console does not guess, and the
  // editor copies the reference instead, for the person to paste into the
  // chat they mean. The path is absolute so it reads the same file in any
  // chat, whatever folder that chat works in.
  const composeInChat = host.chat?.compose
  const addReferenceToChat = useMemo(() => {
    if (!composeInChat) return undefined
    return (reference: string): ReferenceDelivery =>
      composeInChat({ text: reference, inline: true, beside: 'ext:ide', ifUnambiguous: true }) === 'ambiguous'
        ? 'ambiguous'
        : 'composed'
  }, [composeInChat])
  // The chat beside the IDE without a selection: the console's chat, to the
  // right of this pane (reused where the workspace already shows it).
  const openScreen = host.panels?.openScreen
  const openChatBeside = useMemo(() => {
    if (!openScreen) return undefined
    return () => openScreen({ screen: 'chat', relativeTo: 'ext:ide', direction: 'right', sizes: [2, 1] })
  }, [openScreen])
  const openChatBesideRef = useRef(openChatBeside)
  openChatBesideRef.current = openChatBeside

  // A folder named in the chat: unfolded in the tree when it is in this
  // workspace, else browsed itself.
  const folder = useFolderOpening({
    host,
    root,
    tree,
    showHidden,
    setShowHidden,
    reveal: revealFolder,
    changeRoot: (path, onFailed) => {
      setSideTab('files')
      setCollapsed(false)
      changeRootToOpen(path, (outcome, _path, error) => {
        if (outcome === 'failed') onFailed(error)
      })
    },
    openFile: openContextFile,
    // A narrow page's sidebar lies over it.
    showNotice: () => {
      if (narrowRef.current) setCollapsed(true)
    },
  })
  const { open: openFolder, forget: forgetFolder } = folder
  forgetFolderRef.current = forgetFolder

  const appliedContextRef = useRef(0)
  // Asked for with the first `~/` path, and again with the next one after no
  // answer.
  const [home, setHome] = useState<{ askedFor: number; path: string | null } | null>(null)
  /** The `~/` path that couldn't be opened, for want of a home folder. */
  const [homelessPath, setHomelessPath] = useState<string | null>(null)
  useEffect(() => {
    if (!panelContext || panelContext.id === appliedContextRef.current) return
    const context = parseShellPanelContext(panelContext.context)
    if (!context) return
    // A newly mounted shell page receives the context before its persisted
    // root necessarily resolves. Leave file events unapplied until the safe
    // open pipeline can accept them.
    if (context.type === 'file') {
      if (context.homePath !== undefined && !home?.path && home?.askedFor !== panelContext.id) {
        // What was asked for earlier would answer into the wait.
        dropPendingOpen()
        forgetFolder()
        let current = true
        void workspaceHome(host).then((path) => {
          if (current) setHome({ askedFor: panelContext.id, path })
        })
        return () => {
          current = false
        }
      }
      const path = contextFilePath(context, home?.path)
      if (path === null) dropPendingOpen()
      else if (!openContextFile(path, context.line, context.endLine, context.column)) return
      setHomelessPath(path === null ? (context.homePath ?? null) : null)
      appliedContextRef.current = panelContext.id
      forgetFolder()
      return
    }
    if (context.type === 'folder') {
      if (root === null) return
      appliedContextRef.current = panelContext.id
      dropPendingOpen()
      setHomelessPath(null)
      openFolder(context.path)
      return
    }
    // Whatever else is asked for, what was asked for earlier no longer is: its
    // Retry would repeat this one.
    forgetFolder()
    setHomelessPath(null)
    if (context.type === 'agent-terminal') {
      // The agent's own CLI is the interface; shell just provides the terminal
      // it wants. An existing terminal keeps the directory it was opened in,
      // so this opens a NEW tab rooted where the run worked.
      appliedContextRef.current = panelContext.id
      changeRootToOpen(context.cwd)
      const stamp = `${Date.now().toString(36)}`
      dispatchTerminalWorkspace({ type: 'tab-created', tabId: `tab-agent-${stamp}`, paneId: `pane-agent-${stamp}`, root: context.cwd })
      setTerminalOpen(true)
      setTerminalActive(true)
      return
    }
    if (context.type === 'new-worker') {
      appliedContextRef.current = panelContext.id
      setNewWorkerBase('workers')
      return
    }
    if (context.type === 'source-control') {
      // A newly mounted page resolves its own root first; changing it before
      // that would cancel the resolution and skip the restored view state.
      if (root === null) return
      appliedContextRef.current = panelContext.id
      changeRootToOpen(context.cwd)
      setSideTab('scm')
      setCollapsed(false)
      return
    }
    if (context.type === 'commit') {
      if (root === null) return
      appliedContextRef.current = panelContext.id
      changeRootToOpen(context.cwd)
      setFocusCommit((previous) => ({ sha: context.sha, seq: (previous?.seq ?? 0) + 1 }))
      setGitTab('log')
      setGitOpen(true)
      return
    }
    if (root === null || frameEl === null) return
    appliedContextRef.current = panelContext.id
    const rel = context.path.startsWith('/') ? (relativeToRoot(context.path, root) ?? context.path) : context.path
    uncoverEditor()
    openDiffTab(rel, { type: 'change', changeId: context.changeId }, true)
  }, [panelContext, home, host, openContextFile, openFolder, forgetFolder, dropPendingOpen, changeRootToOpen, openDiffTab, uncoverEditor, root, frameEl])

  // ── chat footer summary: the newest turn ──
  const newestTurn = sessionTurns[0] ?? null

  // ── terminal verbs ──
  const openGit = useCallback(
    (tab?: GitTab) => {
      setGitOpen(true)
      if (tab) setGitTab(tab)
      if (terminalDock !== 'editor') setTerminalOpen(false)
      window.requestAnimationFrame(() => {
        frameEl?.querySelector<HTMLElement>('.shui-git-panel[data-state="active"] [data-git-focus]')?.focus()
      })
    },
    [terminalDock, frameEl],
  )
  // The branch menu's "Compare with" (an editor tab of the two logs) and
  // "Show Diff with Working Tree" (the Changes view). Stable, so the
  // memoized menu does not re-render with every render of the page.
  const showInGit = useCallback(
    (request: GitWindowRequest) => {
      if (request.kind === 'diff') {
        // The Changes view: the files that differ, in the sidebar.
        setBranchChanges(request.ref)
        setSideTab('changes')
        setCollapsed(false)
        return
      }
      showTab((state) => openPinned(state, compareTarget(request.ref, request.against)))
    },
    [showTab],
  )
  // "Show history" from a change's menu: the Git window's log, narrowed.
  const [historyFor, setHistoryFor] = useState<{ paths: string[]; seq: number } | null>(null)
  const showHistory = useCallback(
    (paths: string[]) => {
      setHistoryFor((previous) => ({ paths, seq: (previous?.seq ?? 0) + 1 }))
      openGit('log')
    },
    [openGit],
  )
  const closeGit = useCallback(() => {
    // Focus inside the window would fall to the page body with it, where
    // the pane's keys stop working; its toggle keeps them.
    if (frameEl?.querySelector('.shui-git-window')?.contains(document.activeElement)) gitToggleRef.current?.focus()
    setGitOpen(false)
  }, [frameEl])
  const toggleGit = useCallback(() => (gitOpen ? closeGit() : openGit()), [gitOpen, closeGit, openGit])
  const changeTerminalDock = useCallback((next: TerminalDock) => {
    setTerminalOpen(true)
    setTerminalDock(next)
    setTerminalActive(next === 'editor')
  }, [])
  const closeTerminal = useCallback(() => {
    setTerminalOpen(false)
    setTerminalActive(false)
  }, [])
  const toggleTerminal = useCallback(() => {
    if (!terminalOpen) {
      setTerminalOpen(true)
      setTerminalActive(terminalDock === 'editor')
      return
    }
    if (terminalDock === 'editor' && !terminalActive) {
      setTerminalActive(true)
      return
    }
    closeTerminal()
  }, [closeTerminal, terminalActive, terminalDock, terminalOpen])

  // Step through the changes the active view lists: source control rows
  // when that view is up, else the newest turn's files.
  const stepChange = useCallback(
    (delta: 1 | -1) => {
      const entries: { path: string; source: DiffSource }[] =
        sideTab === 'scm'
          ? [...scm.changes, ...scm.unversioned].map((entry) => ({
              path: entry.path,
              source: { type: 'uncommitted' } as DiffSource,
            }))
          : newestTurn
            ? newestTurn.files
                .map((file) => relativeToRoot(file.path, rootRef.current ?? ''))
                .filter((rel): rel is string => rel !== null)
                .map((rel) => ({ path: rel, source: { type: 'turn', turnId: newestTurn.turn_id } as DiffSource }))
            : []
      if (entries.length === 0) return
      const current = activeTabOf(tabsRef.current)
      const index =
        current?.target.kind === 'diff'
          ? entries.findIndex((entry) => tabIdFor(diffTarget(entry.path, entry.source)) === current.id)
          : -1
      const start = delta === 1 ? 0 : entries.length - 1
      const next = entries[index === -1 ? start : (index + delta + entries.length) % entries.length]
      openDiffTab(next.path, next.source)
    },
    [sideTab, scm.changes, scm.unversioned, newestTurn, openDiffTab],
  )

  // The page's verbs, for the palette and for the keyboard while this pane
  // has the focus. The keys stay clear of the console's own.
  // The commands read the page's latest verbs and state through a ref: they
  // register once, instead of again on every read, burst and toggle.
  const verbsRef = useRef({
    frameEl,
    toggleTerminal,
    toggleGit,
    openGit,
    showTab,
    closeTabId,
    revealFolder,
    navigate,
    stepChange,
    compareFile,
    conversationId,
    sessionTurns,
    revertTurnFiles,
  })
  verbsRef.current = {
    frameEl,
    toggleTerminal,
    toggleGit,
    openGit,
    showTab,
    closeTabId,
    revealFolder,
    navigate,
    stepChange,
    compareFile,
    conversationId,
    sessionTurns,
    revertTurnFiles,
  }
  useEffect(
    () =>
      commands?.register([
        {
          id: 'open-file',
          title: 'Go to file',
          detail: 'Find a file in this folder by typing any part of its path',
          keywords: ['quick open', 'open file', 'path', 'cmd+p', 'ctrl+p'],
          shortcut: QUICK_OPEN_SHORTCUT,
          firesWhileTyping: true,
          run: () => setQuickOpen(true),
        },
        {
          id: 'search',
          title: 'Search in files',
          detail: 'Find text across the working directory',
          keywords: ['grep', 'find', 'text'],
          run: () => {
            setSideTab('search')
            setCollapsed(false)
            window.requestAnimationFrame(() => {
              verbsRef.current.frameEl?.querySelector<HTMLElement>('[data-shell-search-input]')?.focus()
            })
          },
        },
        {
          id: 'files',
          title: 'Show the explorer',
          detail: 'The file tree sidebar',
          keywords: ['explorer', 'tree', 'sidebar', 'files'],
          run: () => {
            setSideTab('files')
            setCollapsed(false)
          },
        },
        {
          id: 'source-control',
          title: 'Show source control',
          detail: 'Commit changes, stashes and history',
          keywords: ['git', 'scm', 'commit', 'changes', 'stash', 'history', 'log'],
          run: () => {
            setSideTab('scm')
            setCollapsed(false)
          },
        },
        {
          id: 'toggle-git',
          title: 'Toggle Git',
          detail: 'The Git window: the log, branches and worktrees',
          keywords: ['git', 'log', 'history', 'graph', 'branch', 'commit'],
          shortcut: 'Shift+Alt+G',
          firesWhileTyping: true,
          run: () => verbsRef.current.toggleGit(),
        },
        {
          id: 'worktrees',
          title: 'Show worktrees',
          detail: 'Switch, create, merge and remove git worktrees',
          keywords: ['git', 'worktree', 'branch', 'merge', 'worktrunk'],
          run: () => verbsRef.current.openGit('worktrees'),
        },
        {
          id: 'timeline',
          title: 'Show the timeline',
          detail: 'Every turn of this chat and what it changed',
          keywords: ['history', 'turns', 'rollback', 'revert'],
          run: () => {
            setSideTab('timeline')
            setCollapsed(false)
          },
        },
        {
          id: 'toggle-sidebar',
          title: 'Toggle the sidebar',
          detail: 'Hide or show the sidebar',
          keywords: ['collapse', 'explorer'],
          run: () => setCollapsed((current) => !current),
        },
        {
          id: 'chat-beside',
          title: 'Open chat beside the IDE',
          detail: 'The chat in a column to the right of the editor',
          keywords: ['ask', 'question', 'chat', 'ai', 'explain', 'split'],
          enabled: () => openChatBesideRef.current !== undefined,
          run: () => openChatBesideRef.current?.(),
        },
        {
          id: 'toggle-terminal',
          title: 'Toggle the terminal',
          detail: 'Open or close the terminal for this directory',
          keywords: ['pty', 'console', 'command line'],
          // ⌘J like VS Code (Ctrl+` too). Fires from the editor and from the
          // terminal itself, so one key opens it and hides it again.
          shortcut: { mac: ['Mod+J', 'Ctrl+`'], other: ['Ctrl+`'] },
          firesWhileTyping: true,
          run: () => verbsRef.current.toggleTerminal(),
        },
        {
          id: 'next-tab',
          title: 'Next tab',
          keywords: ['tab', 'file', 'cycle'],
          shortcut: 'Alt+ArrowRight',
          enabled: () => tabsRef.current.tabs.length > 1,
          run: () => verbsRef.current.showTab((state) => cycleTab(state, 1)),
        },
        {
          id: 'previous-tab',
          title: 'Previous tab',
          keywords: ['tab', 'file', 'cycle'],
          shortcut: 'Alt+ArrowLeft',
          enabled: () => tabsRef.current.tabs.length > 1,
          run: () => verbsRef.current.showTab((state) => cycleTab(state, -1)),
        },
        {
          id: 'close-tab',
          title: 'Close the tab',
          keywords: ['tab', 'file', 'close'],
          enabled: () => tabsRef.current.active !== null,
          run: () => {
            const active = tabsRef.current.active
            if (active !== null) verbsRef.current.closeTabId(active)
          },
        },
        {
          id: 'reveal-active',
          title: 'Reveal the active file in the explorer',
          keywords: ['explorer', 'tree', 'locate'],
          enabled: () => tabsRef.current.active !== null,
          run: () => {
            const active = activeTabOf(tabsRef.current)
            if (active && active.target.kind !== 'compare') verbsRef.current.revealFolder(active.target.path)
          },
        },
        {
          id: 'go-to-line',
          title: 'Go to line',
          keywords: ['line', 'jump'],
          enabled: () => activeTabOf(tabsRef.current)?.target.kind === 'file',
          run: () => setGoToLineSeq((value) => value + 1),
        },
        {
          id: 'nav-back',
          title: 'Go back',
          detail: 'The previously opened tab',
          keywords: ['history', 'navigate', 'previous'],
          shortcut: 'Shift+Alt+ArrowLeft',
          enabled: () => canGoBack(historyRef.current),
          run: () => verbsRef.current.navigate(-1),
        },
        {
          id: 'nav-forward',
          title: 'Go forward',
          keywords: ['history', 'navigate', 'next'],
          shortcut: 'Shift+Alt+ArrowRight',
          enabled: () => canGoForward(historyRef.current),
          run: () => verbsRef.current.navigate(1),
        },
        {
          id: 'next-change',
          title: 'Next change',
          detail: 'Open the next changed file as a diff',
          keywords: ['diff', 'change', 'git', 'turn'],
          run: () => verbsRef.current.stepChange(1),
        },
        {
          id: 'previous-change',
          title: 'Previous change',
          detail: 'Open the previous changed file as a diff',
          keywords: ['diff', 'change', 'git', 'turn'],
          run: () => verbsRef.current.stepChange(-1),
        },
        {
          id: 'compare-active',
          title: 'Compare the active file with',
          detail: 'A branch, tag or commit',
          keywords: ['diff', 'git', 'revision', 'branch', 'tag'],
          enabled: () => tabsRef.current.active !== null,
          run: () => {
            const active = activeTabOf(tabsRef.current)
            if (active && active.target.kind !== 'compare') verbsRef.current.compareFile(active.target.path)
          },
        },
        {
          id: 'new-file',
          title: 'New file',
          keywords: ['create', 'explorer'],
          run: () => {
            setSideTab('files')
            setCollapsed(false)
            window.requestAnimationFrame(() => {
              verbsRef.current.frameEl?.querySelector<HTMLElement>('[aria-label="New file"]')?.click()
            })
          },
        },
        {
          id: 'toggle-hidden',
          title: 'Toggle hidden files',
          keywords: ['dotfiles', 'explorer'],
          run: () => setShowHidden((value) => !value),
        },
        {
          id: 'toggle-word-wrap',
          title: 'Toggle word wrap',
          keywords: ['editor', 'wrap', 'lines', 'diff'],
          shortcut: 'Alt+Z',
          run: () => setDiffOptions((value) => ({ ...value, wordWrap: !value.wordWrap })),
        },
        {
          id: 'revert-last-turn',
          title: 'Revert the last turn',
          detail: 'Put every file the last turn changed back',
          keywords: ['rollback', 'undo', 'turn', 'timeline'],
          enabled: () => !!verbsRef.current.conversationId && verbsRef.current.sessionTurns.length > 0,
          run: () => {
            const last = verbsRef.current.sessionTurns[0]
            if (last) void verbsRef.current.revertTurnFiles(last.turn_id)
          },
        },
      ]),
    [commands, host],
  )

  // ── header ──
  // The folder picker is the chat composer's: remembered projects first,
  // a browse to add one, every pick validated by the worker. The branch
  // beside it is the composer's worktree menu, for the IDE's folder.
  const sideViewLabel = SIDE_VIEWS.find((view) => view.id === sideTab)?.label ?? 'Explorer'
  // The branch chip's read of the folder's worktree (shared with it, so no
  // second git): the Commit list's empty state names its scope from it.
  const worktreeHead = useHead(host, sideTab === 'scm' ? root : null, String(gitEpoch))
  // A press on a view icon (./side-view): Search takes the caret into its
  // box, so typing searches instead of landing on the icon.
  const pickSideView = (view: SideView, from: 'strip' | 'rail') => {
    const next = selectSideView({ view: sideTab, collapsed }, view, { from, narrow })
    setSideTab(next.view)
    setCollapsed(next.collapsed)
    if (next.focusSearch) {
      window.requestAnimationFrame(() => {
        frameEl?.querySelector<HTMLElement>('[data-shell-search-input]')?.focus()
      })
    }
  }
  const header = (
    <PageHeader
      className="shui-page-header"
      icon={<SquareTerminal />}
      title="IDE"
      // The rest of the pane's controls, and its Settings, behind one ⋯.
      menu={
        info && root
          ? [
              {
                id: 'terminal',
                label: 'Terminal',
                icon: <Terminal aria-hidden />,
                shortcut: '⌘J',
                checked: terminalOpen,
                onSelect: toggleTerminal,
              },
              {
                id: 'git',
                label: 'Git',
                icon: <GitGraph aria-hidden />,
                shortcut: '⇧⌥G',
                checked: gitOpen,
                onSelect: toggleGit,
              },
              {
                id: 'sidebar',
                label: 'Sidebar',
                icon: panelSide === 'right' ? <PanelRight aria-hidden /> : <PanelLeft aria-hidden />,
                checked: !collapsed,
                onSelect: () => setCollapsed((value) => !value),
              },
              {
                id: 'hidden-files',
                label: 'Hidden files',
                icon: showHidden ? <Eye aria-hidden /> : <EyeOff aria-hidden />,
                checked: showHidden,
                onSelect: () => setShowHidden(!showHidden),
              },
            ]
          : undefined
      }
      // Close is the header's own ✕ beside the ⋯, not a menu row; unsaved
      // edits still ask first.
      onClose={
        onRequestClose
          ? () => {
              void confirmDiscardAllEdits().then((ok) => {
                if (ok) onRequestClose()
              })
            }
          : undefined
      }
    >
      {/* In the header's middle, not its description: that one clips focus
          rings and the chip's larger touch target. */}
      {/* Back / forward first, beside the title, the way a browser and VS
          Code put them: the eye looks for them where navigation starts. */}
      {info && root ? (
        <span className="shui-header-nav">
          <Tooltip>
            <TooltipTrigger
              render={
                <button
                  type="button"
                  className="shui-side-tab"
                  onClick={() => navigate(-1)}
                  disabled={!historyState.back}
                  aria-label="Go back"
                >
                  <ArrowLeft aria-hidden className="shui-side-tab-icon" />
                </button>
              }
            />
            <TooltipContent side="bottom">Go back (Shift+Alt+Left)</TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger
              render={
                <button
                  type="button"
                  className="shui-side-tab"
                  onClick={() => navigate(1)}
                  disabled={!historyState.forward}
                  aria-label="Go forward"
                >
                  <ArrowRight aria-hidden className="shui-side-tab-icon" />
                </button>
              }
            />
            <TooltipContent side="bottom">Go forward (Shift+Alt+Right)</TooltipContent>
          </Tooltip>
        </span>
      ) : null}
      {root ? (
        <span className="shui-header-project">
          <DirectoryPicker
            value={pendingRoot ?? root}
            onChange={changeManualRoot}
            defaultDir={info?.primary_root ?? null}
            externalError={workingDirError}
            className="shui-header-root"
          />
          <WorktreeMenu
            host={host}
            dir={root}
            page={worktreesPage}
            rereadKey={String(harnessTurn.active)}
            side="bottom"
            actions
            onShowInGit={showInGit}
          />
        </span>
      ) : null}
    </PageHeader>
  )

  // The heavy children are memoized; their callbacks keep their identity.
  const openPinnedFile = useCallback((rel: string) => openFileTab(rel, { pin: true }), [openFileTab])
  const refreshTimeline = useCallback(() => {
    turnCache.clear()
    refreshSessionTurns()
    setDiskEpoch((value) => value + 1)
  }, [turnCache, refreshSessionTurns])
  const openTurnFile = useCallback(
    (turnId: string, rel: string, pin: boolean) => openDiffTab(rel, { type: 'turn', turnId }, pin),
    [openDiffTab],
  )
  const revertWholeTurn = useCallback((turnId: string) => void revertTurnFiles(turnId), [revertTurnFiles])
  const revertTurnFile = useCallback(
    (turnId: string, absPath: string) => void revertTurnFiles(turnId, [absPath]),
    [revertTurnFiles],
  )
  const openCommitFile = useCallback(
    (file: CommitFile, details: CommitDetails, pin = true) => {
      openDiffTab(
        file.view,
        { type: 'commit', sha: details.sha, parent: details.parents[0] ?? null, from: file.from },
        pin,
      )
      // A narrow page's Git window covers the editor: step aside for the diff.
      if (narrow) closeGit()
    },
    [openDiffTab, narrow, closeGit],
  )
  const openCompareFile = useCallback(
    (file: CommitFile, ref: string, from?: string) => {
      openDiffTab(file.view, from ? { type: 'compare', ref, from } : { type: 'compare', ref }, true)
      if (narrow) closeGit()
    },
    [openDiffTab, narrow, closeGit],
  )
  const openWorkingFile = useCallback(
    (rel: string) => {
      openFileTab(rel, { pin: true })
      if (narrow) closeGit()
    },
    [openFileTab, narrow, closeGit],
  )
  const openRevision = useCallback(
    (file: CommitFile, sha: string) => {
      showTab((s) => openPinned(s, revisionTarget(file.view, sha)))
      if (narrow) closeGit()
    },
    [showTab, narrow, closeGit],
  )
  const openPreviewFile = useCallback((rel: string) => openFileTab(rel), [openFileTab])
  const openRenderedFile = useCallback(
    (rel: string) => {
      openFileTab(rel, { pin: true })
      setPreviewFileRequest({ path: rel, seq: ++previewSeqRef.current })
    },
    [openFileTab],
  )
  const openMatch = useCallback(
    (rel: string, line: number, column: number, pin: boolean) => openFileTab(rel, { pin, line, column }),
    [openFileTab],
  )
  const openQuickOpen = useCallback(() => setQuickOpen(true), [])
  // ⌘P, the key every editor opens files with. The console's registry keeps
  // it for Print, so the page answers it itself, and only while focus is in
  // this pane (or nowhere): Print still works everywhere else.
  useEffect(() => {
    if (!frameEl) return
    const platform = quickOpenPlatform()
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.repeat || !isQuickOpenKey(event, platform)) return
      const active = document.activeElement
      const inQuickOpen = event.target instanceof Element && event.target.closest('.shui-quick-open') !== null
      const inside = active instanceof Node && frameEl.contains(active)
      if (!inQuickOpen && !inside && active !== document.body) return
      if (!frameEl.isConnected || frameEl.getClientRects().length === 0) return
      event.preventDefault()
      event.stopPropagation()
      setQuickOpen(true)
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [frameEl])
  // The Close of the editor and of a revision tab: either is on screen only
  // while its tab is the active one.
  const closeActiveTab = useCallback(() => {
    const active = tabsRef.current.active
    if (active !== null) void closeTabId(active)
  }, [closeTabId])
  // The strip's close verbs read the tabs when they run.
  const closeOtherTabs = useCallback(
    (id: string) => closeTabIds(tabsRef.current.tabs.filter((tab) => tab.id !== id).map((tab) => tab.id)),
    [closeTabIds],
  )
  const closeTabsRight = useCallback(
    (id: string) => {
      const open = tabsRef.current.tabs
      const index = open.findIndex((tab) => tab.id === id)
      closeTabIds(open.slice(index + 1).map((tab) => tab.id))
    },
    [closeTabIds],
  )
  const closeSavedTabs = useCallback(
    () =>
      closeTabIds(
        tabsRef.current.tabs
          .filter((tab) => tab.target.kind !== 'file' || !dirtyPathsRef.current.has(tab.target.path))
          .map((tab) => tab.id),
      ),
    [closeTabIds],
  )
  const closeAllTabs = useCallback(() => closeTabIds(tabsRef.current.tabs.map((tab) => tab.id)), [closeTabIds])
  const activateTerminal = useCallback(() => setTerminalActive(true), [])
  const terminalTitle = terminalWorkspace.tabs.find((tab) => tab.id === terminalWorkspace.activeTabId)?.title ?? 'zsh'
  const editorTerminal = useMemo(
    () =>
      terminalOpen && terminalDock === 'editor'
        ? { title: terminalTitle, active: terminalActive, onActivate: activateTerminal, onClose: closeTerminal }
        : null,
    [terminalOpen, terminalDock, terminalTitle, terminalActive, activateTerminal, closeTerminal],
  )
  // Read when the overlay opens: the history moves in an effect after the
  // render that changed the tabs. Closed, it keeps one list, so a tab
  // change does not redraw it.
  const recentFiles = useMemo(
    () => (quickOpen ? tabFilePaths(tabs, recentPaths(historyRef.current, 60), 8) : NO_RECENT),
    [quickOpen, tabs],
  )

  if (infoError) {
    return (
      <PageShell style={codeFontStyle}>
        {header}
        <div className="shui-side-note warn pad">
          the IDE needs the worker's coder surface — coder::info failed: {infoError}
        </div>
      </PageShell>
    )
  }
  if (!info || !root) {
    return (
      <PageShell style={codeFontStyle}>
        {header}
        <div className="shui-side-note pad">connecting to IDE worker…</div>
      </PageShell>
    )
  }

  const activityBadges = {
    scm: git?.kind === 'ready' ? git.changes.length : undefined,
    timeline: sessionTurns.length,
  }
  const terminalInEditor = terminalOpen && terminalDock === 'editor'
  const activeSourceTitle = activeDiff?.source.type === 'turn' ? turnTitles.get(activeDiff.source.turnId) : undefined

  return (
    <PageShell style={codeFontStyle}>
      <TurnReviewBridge
        host={host}
        root={root}
        turn={newestTurn}
        turnCache={turnCache}
        isProtected={isProtected}
        epoch={diskEpoch}
        written={summaryWritesRef.current}
        sessionId={conversationId}
        sourceId={paneKey}
        onSelectFile={(path) => {
          if (!newestTurn) return
          uncoverEditor()
          openDiffTab(path, { type: 'turn', turnId: newestTurn.turn_id }, true)
        }}
      />
      {header}
      {/* A narrow page stacks a right dock under the editor, as a bottom one:
          decided here, since the frame is the container the stylesheet's
          narrow rules query, and a container query cannot style its own. */}
      <div ref={setFrameEl} className="shui-workspace-frame">
        {narrow && !collapsed ? (
          <button type="button" className="shui-sidebar-scrim" aria-label="Hide sidebar" onClick={() => setCollapsed(true)} />
        ) : null}
        <PageBody side={panelSide}>
          <PageSidebar
            label={sideViewLabel}
            side={panelSide}
            // The sidebar's top row is the view strip, as in the reference
            // sidebar: one icon per view and an overflow menu at its end.
            // Each view then names itself in its own section header.
            header={
              <ActivityBar
                active={sideTab}
                badges={activityBadges}
                changes={branchChanges !== null}
                onSelect={(view) => pickSideView(view, 'strip')}
              >
                <DropdownMenu>
                  <Tooltip>
                    <TooltipTrigger
                      render={
                        <DropdownMenuTrigger asChild>
                          <button type="button" className="shui-activity-more" aria-label="Sidebar options">
                            <Ellipsis aria-hidden className="shui-activity-icon" />
                          </button>
                        </DropdownMenuTrigger>
                      }
                    />
                    <TooltipContent side="bottom">More</TooltipContent>
                  </Tooltip>
                  <DropdownMenuContent align="end" className="shui-context-menu">
                    <DropdownMenuCheckboxItem checked={showHidden} onCheckedChange={(next) => setShowHidden(next === true)}>
                      Show hidden files
                    </DropdownMenuCheckboxItem>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem onSelect={() => explorerActions.newWorker('workers')}>New worker</DropdownMenuItem>
                    <DropdownMenuItem onSelect={() => workspaceTree.refresh()}>Refresh explorer</DropdownMenuItem>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem onSelect={() => setCollapsed(true)}>Hide sidebar</DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              </ActivityBar>
            }
            storageKey={`shell:${tabId || 'page'}:sidebar`}
            defaultWidth={SIDEBAR_DEFAULT_WIDTH}
            minWidth={SIDEBAR_MIN_WIDTH}
            maxWidth={SIDEBAR_MAX_WIDTH}
            collapsible
            collapsed={collapsed}
            onCollapsedChange={setCollapsed}
            resizable
            narrow={narrow}
            hidden={narrow && collapsed}
            className="shui-sidebar"
            collapsedActions={
              <ActivityBar
                active={sideTab}
                orientation="vertical"
                badges={activityBadges}
                changes={branchChanges !== null}
                onSelect={(view) => pickSideView(view, 'rail')}
              />
            }
          >
            <div className="shui-side-body">
              <div className="shui-side-view">
                {/* The explorer stays mounted behind the other views: its
                    tree model, expansion and scroll position are costly to
                    rebuild, and coming back to it must be instant. */}
                <div className="shui-side-pane" hidden={sideTab !== 'files'}>
                  {pendingRoot !== null || tree === null ? (
                    <div className="shui-side-note">opening {lastSegments(pendingRoot ?? root ?? '')}…</div>
                  ) : (
                    <FilesTab
                      tree={tree}
                      gitStatus={treeGitStatus}
                      theme={theme}
                      hiddenFiltered={!showHidden}
                      rootLabel={rootLabel}
                      expanded={expanded}
                      onExpandedChange={setExpanded}
                      onExpandDir={ensureDir}
                      loadingDirs={loadingDirs}
                      reveal={reveal}
                      onRevealed={onRevealed}
                      activePath={tabVisible ? (activeTab?.target.path ?? null) : null}
                      onActivateFile={openPreviewFile}
                      onPinFile={openPinnedFile}
                      onOpenPreview={openRenderedFile}
                      onPrefetchFile={prefetcher.prefetch}
                      onPrefetchDir={workspaceTree.prefetchDir}
                      onPrefetchCancel={prefetcher.cancel}
                      actions={explorerActions}
                    />
                  )}
                </div>
                {sideTab === 'files' ? null : sideTab === 'search' ? (
                  <SearchTab
                    host={host}
                    root={root}
                    memoryKey={paneKey}
                    request={searchRequest}
                    onOpenMatch={openMatch}
                    onPreviewFile={openPreviewFile}
                    onPinFile={openPinnedFile}
                    onRevealFolder={revealFolder}
                    dirtyPaths={dirtyPaths}
                    openPaths={openFilePaths}
                    confirm={confirm}
                  />
                ) : sideTab === 'changes' && branchChanges !== null && root !== null ? (
                  <BranchChangesView
                    key={branchChanges}
                    host={host}
                    root={root}
                    refName={branchChanges}
                    // Every disk or index change, whichever view is open.
                    refreshKey={diskEpoch}
                    activeView={activeDiff?.source.type === 'compare' ? activeDiff.path : null}
                    onOpenDiff={openDiffTab}
                    onClose={() => {
                      setBranchChanges(null)
                      setSideTab('scm')
                    }}
                  />
                ) : sideTab === 'scm' ? (
                  <SourceControlTab
                    host={host}
                    root={root}
                    conversationId={conversationId}
                    memoryKey={paneKey}
                    scm={scm}
                    refreshEpoch={gitEpoch}
                    activeDiff={activeDiff ? { path: activeDiff.path, source: activeDiff.source } : null}
                    onOpenDiff={openDiffTab}
                    onOpenFile={openPinnedFile}
                    onCompare={compareFile}
                    onShowHistory={showHistory}
                    onDeleteFile={(rel) => explorerActions.remove(rel, false)}
                    onRunInTerminal={runInTerminal}
                    onChanged={afterDiskChange}
                    worktree={worktreeHead ? { top: worktreeHead.worktree, dirty: worktreeHead.dirty } : null}
                  />
                ) : (
                  <TimelineTab
                    turns={sessionTurns}
                    root={root}
                    hasSession={!!conversationId}
                    runningTurnId={harnessTurn.active ? harnessTurn.turnId : null}
                    activeTurnId={activeDiff?.source.type === 'turn' ? activeDiff.source.turnId : null}
                    activePath={activeDiff?.source.type === 'turn' ? activeDiff.path : null}
                    reverting={reverting}
                    note={timelineNote}
                    onRefresh={refreshTimeline}
                    onOpenFile={openTurnFile}
                    onOpenWorkingFile={openPinnedFile}
                    onRevertTurn={revertWholeTurn}
                    onRevertFile={revertTurnFile}
                  />
                )}
              </div>
            </div>
          </PageSidebar>

          <PageMain>
            {/* The editor column and, under or beside it, the docked Git
                window or terminal: the panel starts after the sidebar, as
                VS Code's does, never under it. A narrow page stacks a right
                dock under the editor, as a bottom one. */}
            <div className={`shui-main-frame terminal-${gitOpen || (narrow && terminalDock === 'right') ? 'bottom' : terminalDock}`}>
            <div className="shui-main-column">
            {workingDirError ? (
              <Panel className="shui-review-notice warn" role="alert">
                <span className="shui-review-notice-icon" aria-hidden="true">
                  <CircleAlert />
                </span>
                <span className="shui-review-notice-copy">
                  <span className="shui-review-notice-title">Working directory unavailable</span>
                  <span className="shui-review-notice-detail">{workingDirError}</span>
                </span>
                <span className="shui-review-notice-actions">
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    onClick={() => {
                      const next = workingDirRef.current
                      if (next === null) return
                      if (workingDirRetryTimerRef.current !== null) {
                        window.clearTimeout(workingDirRetryTimerRef.current)
                        workingDirRetryTimerRef.current = null
                      }
                      workingDirRetryRef.current = { path: next, failures: 0 }
                      setWorkingDirError(null)
                      setWorkingDirRetryEpoch((epoch) => epoch + 1)
                    }}
                  >
                    <RefreshCw aria-hidden="true" />
                    Retry
                  </Button>
                </span>
              </Panel>
            ) : null}
            {missingRoot ? (
              <Panel className="shui-review-notice warn" role="status">
                <span className="shui-review-notice-icon" aria-hidden="true">
                  <FolderX />
                </span>
                <span className="shui-review-notice-copy">
                  <span className="shui-review-notice-title">The folder you had open is gone</span>
                  <span className="shui-review-notice-detail" title={missingRoot}>
                    {missingRoot} was deleted or moved. Showing {rootLabel} instead.
                  </span>
                </span>
                <span className="shui-review-notice-actions">
                  <Button type="button" variant="ghost" size="sm" onClick={() => setMissingRoot(null)}>
                    Dismiss
                  </Button>
                </span>
              </Panel>
            ) : null}
            {folder.notice ? (
              <Panel className="shui-review-notice warn" role="alert">
                <span className="shui-review-notice-icon" aria-hidden="true">
                  <CircleAlert />
                </span>
                <span className="shui-review-notice-copy">
                  <span className="shui-review-notice-title">Folder could not be opened</span>
                  <span className="shui-review-notice-detail">{folder.notice}</span>
                </span>
                <span className="shui-review-notice-actions">
                  <Button type="button" variant="ghost" size="sm" onClick={folder.forget}>
                    Dismiss
                  </Button>
                </span>
              </Panel>
            ) : null}
            {homelessPath !== null ? (
              <Panel className="shui-review-notice warn" role="alert">
                <span className="shui-review-notice-icon" aria-hidden="true">
                  <CircleAlert />
                </span>
                <span className="shui-review-notice-copy">
                  <span className="shui-review-notice-title">{homelessPath} could not be opened</span>
                  <span className="shui-review-notice-detail">
                    The IDE&apos;s worker didn&apos;t say where the home folder is. If it stays so, start it with HOME set.
                  </span>
                </span>
                <span className="shui-review-notice-actions">
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    onClick={() => {
                      appliedContextRef.current = 0
                      setHomelessPath(null)
                      setHome(null)
                    }}
                  >
                    <RefreshCw aria-hidden="true" />
                    Retry
                  </Button>
                </span>
              </Panel>
            ) : null}
            {pendingOpenError ? (
              <Panel className="shui-review-notice warn" role="alert">
                <span className="shui-review-notice-icon" aria-hidden="true">
                  <CircleAlert />
                </span>
                <span className="shui-review-notice-copy">
                  <span className="shui-review-notice-title">File could not be opened</span>
                  <span className="shui-review-notice-detail">{pendingOpenError}</span>
                </span>
                <span className="shui-review-notice-actions">
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    onClick={() => {
                      pendingOpenRetryRef.current = 0
                      pendingOpenWaitingForRetryRef.current = false
                      setPendingOpenError(null)
                      setOpenBump((bump) => bump + 1)
                    }}
                  >
                    <RefreshCw aria-hidden="true" />
                    Retry
                  </Button>
                </span>
              </Panel>
            ) : null}

            {tabs.tabs.length > 0 || terminalInEditor ? (
              <EditorTabs
                tabs={tabs}
                dirtyPaths={dirtyPaths}
                missingPaths={shownMissing}
                tabVisible={tabVisible}
                gitStatus={tabGitStatus}
                turnTitles={turnTitles}
                terminal={editorTerminal}
                onActivate={activateTabId}
                onClose={closeTabId}
                onPin={pinTabId}
                onCloseOthers={closeOtherTabs}
                onCloseRight={closeTabsRight}
                onCloseSaved={closeSavedTabs}
                onCloseAll={closeAllTabs}
                onReveal={revealFolder}
                onCopyPath={explorerActions.copyPath}
                onCompare={compareFile}
                onOpenFile={openPinnedFile}
              />
            ) : null}

            {terminalMounted && terminalDock === 'editor' ? (
              <TerminalPanel
                state={terminalWorkspace}
                dispatch={dispatchTerminalWorkspace}
                root={root}
                visible
                router={terminalRouter}
                leaseStore={terminalLeaseStore}
                storageKey={terminalStorageKey}
                connectionCoordinators={terminalConnectionCoordinators}
                dock={terminalDock}
                size={terminalBottomSize}
                onDockChange={changeTerminalDock}
                narrow={narrow}
                onSizeChange={setTerminalBottomSize}
                onClose={closeTerminal}
                hidden={!(terminalInEditor && terminalActive)}
              />
            ) : null}
            {terminalInEditor && terminalActive ? null : activeFilePath !== null ? (
              <EditorPane
                // One pane per file: an agent-side write to it (fileBump)
                // refills this one from the refreshed cache entry in place.
                // Keyed by folder too: the same path in another worktree is
                // another file, and must not inherit this one's cursor.
                key={`${root ?? ''}\u0000${activeFilePath}`}
                host={host}
                root={root}
                rootLabel={rootLabel}
                relPath={activeFilePath}
                cache={cacheRef.current}
                cacheEpoch={fileBump}
                createObjectUrl={objectUrlsRef.current.create}
                wordWrap={diffOptions.wordWrap}
                reveal={revealLineRequest?.path === activeFilePath ? revealLineRequest : null}
                onRevealHandled={onRevealHandled}
                previewRequest={previewFileRequest?.path === activeFilePath ? previewFileRequest : null}
                onPreviewHandled={onPreviewHandled}
                goToLineSeq={goToLineSeq}
                onDirtyChange={onDirtyChange}
                onRevealDir={revealFolder}
                onCompare={compareFile}
                missing={shownMissing.has(activeFilePath)}
                protectedPath={isProtected(activeFilePath)}
                onMissing={onFileMissing}
                onClose={closeActiveTab}
                onAddToChat={addReferenceToChat}
                conversationId={conversationId}
                onQuickOpen={openQuickOpen}
              />
            ) : activeDiff !== null ? (
              <DiffTab
                key={activeDiffId ?? 'diff'}
                rootLabel={rootLabel}
                path={activeDiff.path}
                source={activeDiff.source}
                sourceTitle={activeSourceTitle}
                state={activeDiffState}
                options={diffOptions}
                onOptionsChange={setDiffOptions}
                onReload={reloadActiveDiff}
                onRevealDir={revealFolder}
                actions={diffActions}
                compareRefs={activeDiff.source.type === 'compare' ? compareRefs : undefined}
                busy={scm.busy || reverting !== null}
                places={diffPlacesRef.current}
                placeId={activeDiffId ?? undefined}
              />
            ) : activeCompare !== null && root !== null ? (
              <GitCompareTab
                key={activeTab?.id}
                host={host}
                root={root}
                page={worktreesPage}
                refName={activeCompare.ref}
                against={activeCompare.against}
                onOpenCommitFile={openCommitFile}
                onOpenCompareFile={openCompareFile}
                onOpenWorkingFile={openWorkingFile}
                onOpenRevision={openRevision}
              />
            ) : activeRevision !== null && activeTab !== null ? (
              <RevisionPane
                key={activeTab.id}
                host={host}
                root={root}
                rootLabel={rootLabel}
                relPath={activeRevision.path}
                sha={activeRevision.sha}
                id={activeTab.id}
                cache={revisionCacheRef.current}
                wordWrap={diffOptions.wordWrap}
                onRevealDir={revealFolder}
                onClose={closeActiveTab}
                onQuickOpen={openQuickOpen}
              />
            ) : browsePath !== null ? (
              <WorkspaceBrowser
                tree={tree}
                path={browsePath}
                rootLabel={rootLabel}
                onOpenFolder={(relPath) => {
                  setBrowsePath(relPath)
                  if (relPath !== '') revealFolder(relPath)
                }}
                onOpenFile={(rel) => openFileTab(rel, { pin: true })}
              />
            ) : (
              <>
              <EditorWarmup />
              <ShellLauncher
                root={root}
                pendingRoot={pendingRoot}
                defaultRoot={info?.primary_root ?? null}
                rootError={workingDirError}
                onChangeRoot={changeManualRoot}
                git={git}
                turns={sessionTurns}
                hasSession={!!conversationId}
                turnRunning={harnessTurn.active}
                recent={tabFilePaths(tabs, recentPaths(historyRef.current, 60), 6)}
                onOpenFile={(rel) => openFileTab(rel, { pin: true })}
                onQuickOpen={() => setQuickOpen(true)}
                onSearch={() => {
                  setSideTab('search')
                  setCollapsed(false)
                  window.requestAnimationFrame(() => {
                    frameEl?.querySelector<HTMLElement>('[data-shell-search-input]')?.focus()
                  })
                }}
                onOpenChanges={() => {
                  setSideTab('scm')
                  setCollapsed(false)
                }}
                onOpenGit={() => openGit()}
                onOpenTimeline={() => {
                  setSideTab('timeline')
                  setCollapsed(false)
                }}
                onOpenTerminal={() => {
                  setTerminalOpen(true)
                  setTerminalActive(true)
                }}
                // Browse opens the workspace browser in this pane and shows
                // the sidebar tree beside it.
                onOpenFiles={() => {
                  setBrowsePath('')
                  setSideTab('files')
                  setCollapsed(false)
                }}
              />
              </>
            )}
            </div>
            {gitMounted && root !== null ? (
              <DockPanel
                hidden={!gitOpen}
                dock="bottom"
                size={terminalBottomSize}
                narrow={narrow}
                maximized={narrow}
                label="Git"
                noun="Git window"
                onSizeChange={setTerminalBottomSize}
              >
                <GitToolWindow
                  host={host}
                  root={root}
                  page={worktreesPage}
                  open={gitOpen}
                  tab={gitTab}
                  onTabChange={setGitTab}
                  onHide={closeGit}
                  narrow={narrow}
                  paneKey={paneKey}
                  onOpenCommitFile={openCommitFile}
                  onOpenCompareFile={openCompareFile}
                  onOpenWorkingFile={openWorkingFile}
                  onOpenRevision={openRevision}
                  focusPaths={historyFor}
                  focusCommit={focusCommit}
                />
              </DockPanel>
            ) : null}
            {/* The Git window taking the docked slot hides the terminal, which
                stays mounted with its shells attached. */}
            {terminalMounted && terminalDock !== 'editor' ? (
              <TerminalPanel
                state={terminalWorkspace}
                dispatch={dispatchTerminalWorkspace}
                root={root}
                visible
                router={terminalRouter}
                leaseStore={terminalLeaseStore}
                storageKey={terminalStorageKey}
                connectionCoordinators={terminalConnectionCoordinators}
                dock={terminalDock}
                size={terminalDock === 'bottom' ? terminalBottomSize : terminalRightSize}
                onDockChange={changeTerminalDock}
                narrow={narrow}
                onSizeChange={terminalDock === 'bottom' ? setTerminalBottomSize : setTerminalRightSize}
                onClose={closeTerminal}
                hidden={!terminalOpen || gitOpen}
              />
            ) : null}
            </div>
          </PageMain>
        </PageBody>
        <QuickOpen
          host={host}
          root={root}
          open={quickOpen}
          onOpenChange={setQuickOpen}
          recent={recentFiles}
          onOpenFile={openPinnedFile}
        />
        {newWorkerBase !== null && root !== null ? (
          <NewWorkerDialog
            host={host}
            root={root}
            baseDir={newWorkerBase}
            onCreated={onWorkerCreated}
            onClose={() => setNewWorkerBase(null)}
          />
        ) : null}
        {confirmDialog}
        <ConfirmDialog
          open={pendingDiscard !== null}
          onOpenChange={(open) => {
            if (!open) setPendingDiscard(null)
          }}
          title={`Discard changes in ${pendingDiscard ? lastSegments(pendingDiscard.path, 1) : ''}?`}
          description="Your uncommitted changes are lost, and an untracked file is deleted. This can't be undone."
          confirmLabel="Discard changes"
          onConfirm={() => {
            const change = pendingDiscard
            setPendingDiscard(null)
            if (change) void runDiscard(change)
          }}
          onCancel={() => setPendingDiscard(null)}
        />
      </div>
    </PageShell>
  )
}

/** What a turn list says about the records behind it: which turns, which
    of them ended, and the files each touched. */
function turnsShape(turns: readonly SessionTurnSummary[]): string {
  return turns
    .map((turn) => `${turn.turn_id}:${turn.ended_at ?? ''}:${turn.files.map((file) => `${file.path}${file.kind}`).join(',')}`)
    .join('\n')
}
