import {
  Check,
  ChevronDown,
  ChevronRight,
  CornerDownLeft,
  Ellipsis,
  FolderPlus,
  FolderX,
  GitBranch,
  Pencil,
  X,
} from '@iii-workers/icons'
import {
  type ReactNode,
  type RefObject,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { FolderGlyph } from '@/components/projects/ProjectDot'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { Popover, PopoverContent } from '@/components/shadcn/popover'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { SearchField } from '@/components/ui/SearchField'
import { SheetPage } from '@/components/ui/SheetNavigation'
import { SHEET_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import {
  deleteSavedFolder,
  listSavedFolders,
  type SavedFolder,
  upsertSavedFolder,
} from '@/lib/backend/folders'
import type { ProjectColor } from '@/lib/backend/projects'
import { PortalScope } from '@/lib/ui-scope'
import { cn } from '@/lib/utils'
import {
  errMsg,
  validateWorkspaceDir,
  WORKSPACE_LIST_FUNCTION_ID,
  WORKSPACE_ROOTS_FUNCTION_ID,
  WORKSPACE_VALIDATE_FUNCTION_ID,
} from '@/lib/working-dir'
import {
  listWorktrees,
  shortWorktreeId,
  type WorktreeInfo,
  type WorktreeLifecycle,
  worktreeIndicators,
} from '@/lib/worktrees'
import { basename, FolderBrowser, isAbsPath, parentOf } from './FolderBrowser'
import { asSentence, FolderNotice, type FolderProblem } from './FolderNotice'
import { OpenFolderPicker } from './OpenFolderPicker'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

/**
 * Per-session working-directory picker, project-switcher style.
 *
 * Opens to your harness projects (most-recent first) — pick one in a click,
 * or "Add folder" to browse for a new directory (`FolderBrowser`: a dialog
 * with parent columns on desktop, the same sheet on phones). The search box
 * filters projects live; pasting an absolute path selects it. Every
 * selection — pasted, remembered, or browsed — is
 * validated against the live shell worker before it's accepted, and the
 * worker-echoed canonical path is what gets stored. The chosen dir is what the
 * harness scopes the chat to (`fs_scope.root`); it is re-scopable mid-conversation
 * (a change drops a visible transcript marker).
 */

/** Optional worktree section, gated on the worktree worker's presence. */
export interface WorktreePickerOptions {
  enabled: boolean
  /**
   * Picking a worktree row. The caller sets the conversation's workingDir to
   * the worktree's path AND claims it for the session.
   */
  onPick: (worktree: WorktreeInfo) => void
}

interface DirectoryPickerProps {
  value: string | null
  /** The project the chat's folder belongs to: the chip's folder wears its colour. */
  color?: ProjectColor
  onChange: (dir: string) => void
  locked?: boolean
  disabled?: boolean
  /**
   * Externally-detected problem with the current value (e.g. the saved dir
   * no longer validates against the live shell). The message is shown only
   * when the user opens the picker.
   */
  externalError?: string | null
  /**
   * The stack's default working directory (harness launch folder). Pinned at
   * the top of the projects view: it is never forgettable and survives
   * re-scoping away, so the launch folder stays one click away. Deduped
   * against the rest of the project list.
   */
  defaultDir?: string | null
  /** Show the worktrees tab next to directory browsing. */
  worktrees?: WorktreePickerOptions
  className?: string
  /**
   * `inline` is the text-only trigger used when the picker is part of a
   * sentence; `chip` is a small dropdown button (folder, name, caret) for a
   * dialog corner, with a tooltip naming the full path; `action` is the word
   * "Change…" at the end of a row that already names the folder.
   */
  triggerAppearance?: 'default' | 'inline' | 'chip' | 'action'
  /** Trigger copy while no directory has been resolved yet. */
  emptyLabel?: string
  /** Render only the picker content inside an existing sheet page. */
  presentation?: 'trigger' | 'embedded'
  /** Called after an embedded picker accepts a directory. */
  onSelect?: () => void
  /** Which edge of the default trigger the popover lines up with. */
  popoverAlign?: 'start' | 'end'
  /**
   * A "No project" row at the head of the list, for a chat that should
   * start without a folder. `selected` when that is the current choice;
   * the trigger then reads the row's label.
   */
  noProject?: { selected: boolean; onSelect: () => void }
}

const NO_PROJECT_LABEL = 'No project'

/** One row for every list here: 50px and 16px under a finger, 36px with a pointer. */
const ROW =
  'flex min-h-12.5 min-w-0 flex-1 items-center gap-3 rounded-md px-2 py-1 text-left font-inter text-base text-ink md:min-h-9 md:gap-2.5 md:text-sm'
const ROW_ICON = 'size-5 shrink-0 text-ink-faint md:size-4'
const NOTE =
  'px-2 py-6 text-center font-inter text-sm text-ink-faint md:text-body'

/** A row and what sits beside it: the wash covers both. */
function RowFrame({
  selected,
  children,
}: {
  selected: boolean
  children: ReactNode
}) {
  return (
    <div
      className={cn(
        'group flex min-w-0 items-center rounded-md hover:bg-surface-hover',
        selected && 'bg-surface-selected hover:bg-surface-active',
      )}
    >
      {children}
    </div>
  )
}

/** The "No project" row: no folder, so no rename or forget. */
function NoProjectRow({
  selected,
  disabled,
  onSelect,
}: {
  selected: boolean
  disabled: boolean
  onSelect: () => void
}) {
  return (
    <RowFrame selected={selected}>
      <Pressable
        disabled={disabled}
        onClick={onSelect}
        aria-current={selected ? 'true' : undefined}
        className={ROW}
      >
        <FolderX aria-hidden className={ROW_ICON} />
        <span className="min-w-0 flex-1 truncate">{NO_PROJECT_LABEL}</span>
        {selected ? (
          <Check className="size-4.5 shrink-0 md:size-4" aria-hidden />
        ) : null}
      </Pressable>
    </RowFrame>
  )
}

function withProject(
  projects: SavedFolder[],
  project: SavedFolder,
): SavedFolder[] {
  return [
    project,
    ...projects.filter((item) => item.path !== project.path),
  ].sort((a, b) => b.last_used_at - a.last_used_at)
}

/** A saved folder: one tap uses it, and its name can change or it can go. */
function ProjectRow({
  project,
  selected,
  hint,
  touch,
  disabled,
  renaming,
  draftName,
  onDraftNameChange,
  onSelect,
  onBeginRename,
  onCancelRename,
  onSaveRename,
  onForget,
}: {
  project: SavedFolder
  selected: boolean
  /** Faint trailing text: "default" for the pinned row, the parent folder
 when two projects share a name. */
  hint?: string
  /** In the sheet: rename and forget wait behind one button. */
  touch: boolean
  disabled: boolean
  renaming: boolean
  draftName: string
  onDraftNameChange: (name: string) => void
  onSelect: () => void
  onBeginRename: () => void
  onCancelRename: () => void
  onSaveRename: () => void
  onForget?: () => void
}) {
  // Choosing Rename swaps the row for a field that takes the focus; the
  // closing menu must not pull it back to a button that is gone.
  const renameChosen = useRef(false)
  if (renaming) {
    return (
      <form
        className="flex min-h-12.5 min-w-0 items-center gap-2 rounded-md bg-surface-selected px-2 md:min-h-9 md:gap-2.5"
        onSubmit={(event) => {
          event.preventDefault()
          onSaveRename()
        }}
      >
        <FolderGlyph className={touch ? 'size-5' : undefined} />
        <input
          // biome-ignore lint/a11y/noAutofocus: rename starts from an explicit pointer/keyboard action
          autoFocus
          name="project-name"
          aria-label={`Name for ${project.path}`}
          value={draftName}
          onChange={(event) => onDraftNameChange(event.target.value)}
          className="h-10 min-w-0 flex-1 rounded-sm border border-input bg-field px-2 font-inter text-base text-ink outline-none focus-visible:ring-3 focus-visible:ring-ring/50 md:h-7 md:text-sm"
        />
        <span className="flex shrink-0 items-center md:gap-0.5">
          <IconButton
            label={`Save name for ${project.path}`}
            tooltip={false}
            size={touch ? 'touch' : 'sm'}
            type="submit"
            disabled={disabled}
          >
            <Check aria-hidden />
          </IconButton>
          <IconButton
            label="Cancel rename"
            tooltip={false}
            size={touch ? 'touch' : 'sm'}
            onClick={onCancelRename}
          >
            <X aria-hidden />
          </IconButton>
        </span>
      </form>
    )
  }

  return (
    <RowFrame selected={selected}>
      <Pressable
        disabled={disabled}
        onClick={onSelect}
        aria-current={selected ? 'true' : undefined}
        className={ROW}
        title={project.path}
      >
        <FolderGlyph className={touch ? 'size-5' : undefined} />
        <span className="min-w-0 flex-1 truncate">{project.name}</span>
        {hint ? (
          <span className="max-w-32 min-w-0 truncate text-body text-ink-faint">
            {hint}
          </span>
        ) : null}
        {selected ? (
          <Check className="size-4.5 shrink-0 md:size-4" aria-hidden />
        ) : null}
      </Pressable>
      {touch ? (
        <DropdownMenu>
          <DropdownMenuTrigger
            render={
              <IconButton
                label={`More for ${project.name}`}
                tooltip={false}
                size="touch"
              >
                <Ellipsis className="size-5" aria-hidden />
              </IconButton>
            }
          />
          <DropdownMenuContent
            align="end"
            finalFocus={() => !renameChosen.current}
          >
            <DropdownMenuItem
              onClick={() => {
                renameChosen.current = true
                onBeginRename()
              }}
            >
              <Pencil aria-hidden />
              Rename
            </DropdownMenuItem>
            {onForget ? (
              <DropdownMenuItem onClick={onForget}>
                <X aria-hidden />
                Forget this folder
              </DropdownMenuItem>
            ) : null}
          </DropdownMenuContent>
        </DropdownMenu>
      ) : (
        // With a pointer the two wait for the row's hover or focus.
        <span className="flex shrink-0 items-center gap-0.5 pr-1 opacity-0 group-focus-within:opacity-100 group-hover:opacity-100 pointer-coarse:opacity-100">
          <IconButton
            label={`Rename ${project.name}`}
            tooltip="Rename folder"
            size="sm"
            onClick={onBeginRename}
          >
            <Pencil aria-hidden />
          </IconButton>
          {onForget ? (
            <IconButton
              label={`Forget ${project.name}`}
              tooltip="Forget this folder"
              size="sm"
              onClick={onForget}
            >
              <X aria-hidden />
            </IconButton>
          ) : null}
        </span>
      )}
    </RowFrame>
  )
}

/** What a worktree's state means for choosing it. Nothing to say: no pill. */
const WORKTREE_STATE: Partial<
  Record<WorktreeLifecycle, { label: string; attention?: true }>
> = {
  claimed: { label: 'Claimed' },
  landing: { label: 'Landing' },
  'land-blocked': { label: 'Land blocked', attention: true },
  orphaned: { label: 'Orphaned' },
}

/** `api · 4f2a · 2 ahead · uncommitted changes`, or that its folder is gone. */
function worktreeLine(wt: WorktreeInfo, repo: string | null): string {
  const { dirty, ahead } = worktreeIndicators(wt.status)
  return [
    repo,
    shortWorktreeId(wt.worktree_id),
    wt.lifecycle === 'orphaned' ? 'folder is gone' : null,
    ahead > 0 ? `${ahead} ahead` : null,
    dirty ? 'uncommitted changes' : null,
  ]
    .filter(Boolean)
    .join(' · ')
}

function WorktreeRow({
  worktree: wt,
  repo,
  selected,
  disabled,
  onPick,
}: {
  worktree: WorktreeInfo
  /** The repository's name, when the list holds more than one. */
  repo: string | null
  selected: boolean
  disabled: boolean
  onPick: () => void
}) {
  const gone = wt.lifecycle === 'orphaned'
  const landing = wt.lifecycle === 'landing'
  const state =
    WORKTREE_STATE[wt.lifecycle] ??
    (wt.session_id ? WORKTREE_STATE.claimed : undefined)
  return (
    <RowFrame selected={selected}>
      <Pressable
        disabled={disabled || gone || landing}
        onClick={onPick}
        aria-current={selected ? 'true' : undefined}
        title={
          gone
            ? `${wt.path}: the folder is gone`
            : landing
              ? `${wt.path}: landing, so it can't change chats now`
              : wt.session_id
                ? `${wt.path}: claimed by ${wt.session_id}`
                : wt.path
        }
        className={ROW}
      >
        <GitBranch className={ROW_ICON} aria-hidden />
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="truncate font-mono text-sm md:text-body">
            {wt.branch}
          </span>
          <span className="truncate text-body text-ink-faint md:text-xs">
            {worktreeLine(wt, repo)}
          </span>
        </span>
        {state ? (
          <span
            className={cn(
              'shrink-0 rounded-full px-2 py-px text-xs font-medium',
              state.attention
                ? 'bg-attention-surface text-attention'
                : 'bg-muted text-ink-faint',
            )}
          >
            {state.label}
          </span>
        ) : null}
        {selected ? (
          <Check className="size-4.5 shrink-0 md:size-4" aria-hidden />
        ) : null}
      </Pressable>
    </RowFrame>
  )
}

/** Folders or worktrees: the two lists a chat's folder comes from. */
function ViewTab({
  selected,
  onSelect,
  children,
}: {
  selected: boolean
  onSelect: () => void
  children: ReactNode
}) {
  return (
    <Pressable
      role="tab"
      aria-selected={selected}
      onClick={onSelect}
      className={cn(
        'h-11 flex-1 rounded-lg font-inter text-sm font-medium md:h-7 md:rounded-md md:text-body',
        selected
          ? 'bg-surface-selected text-ink'
          : 'text-ink-faint hover:text-ink',
      )}
    >
      {children}
    </Pressable>
  )
}

/** The saved folder no longer validates, in the words the chat was given. */
function externalProblem(error: string | null | undefined) {
  return error ? { title: asSentence(error) } : null
}

// Re-exported for existing consumers/tests; canonical home is lib/working-dir.
export {
  WORKSPACE_LIST_FUNCTION_ID,
  WORKSPACE_ROOTS_FUNCTION_ID,
  WORKSPACE_VALIDATE_FUNCTION_ID,
}

/** Select a validated directory from recent projects, folders, or managed worktrees. */
export function DirectoryPicker({
  value,
  color,
  onChange,
  locked,
  disabled,
  externalError,
  defaultDir,
  worktrees,
  className,
  triggerAppearance = 'default',
  emptyLabel = 'Choose folder',
  presentation = 'trigger',
  onSelect,
  popoverAlign = 'end',
  noProject,
}: DirectoryPickerProps) {
  const embedded = presentation === 'embedded'
  const [open, setOpen] = useState(false)
  const [view, setView] = useState<'projects' | 'browse' | 'worktrees'>(
    'projects',
  )
  const [projects, setProjects] = useState<SavedFolder[]>([])
  const [projectsLoading, setProjectsLoading] = useState(true)
  const [query, setQuery] = useState('')
  const [renamingPath, setRenamingPath] = useState<string | null>(null)
  const [projectName, setProjectName] = useState('')
  // desktop "Add folder" dialog (phones browse inside the sheet instead)
  const [browseOpen, setBrowseOpen] = useState(false)
  const [problem, setProblem] = useState<FolderProblem | null>(null)
  const [validating, setValidating] = useState<string | null>(null)
  // worktrees state
  const [wtRows, setWtRows] = useState<WorktreeInfo[]>([])
  const [wtLoading, setWtLoading] = useState(false)
  const [wtError, setWtError] = useState<string | null>(null)
  const triggerRef = useRef<HTMLButtonElement>(null)
  const mobileSheet = useMediaQuery(SHEET_QUERY)
  const browseInDialog = !embedded && !mobileSheet
  const touch = embedded || mobileSheet

  const refreshProjects = useCallback(async () => {
    setProjectsLoading(true)
    try {
      setProjects(await listSavedFolders())
    } catch (err) {
      setProblem({
        title: "Can't load folders",
        detail: asSentence(errMsg(err)),
      })
    } finally {
      setProjectsLoading(false)
    }
  }, [])

  const openPanel = useCallback(() => {
    setView('projects')
    setQuery('')
    setRenamingPath(null)
    setProblem(externalProblem(externalError))
    setOpen(true)
    void refreshProjects()
  }, [externalError, refreshProjects])

  useEffect(() => {
    void refreshProjects()
  }, [refreshProjects])

  useEffect(() => {
    if (!embedded) return
    setView('projects')
    setQuery('')
    setRenamingPath(null)
    setProblem(externalProblem(externalError))
    void refreshProjects()
  }, [embedded, externalError, refreshProjects])

  // Keep an externally detected error available for an explicitly opened
  // picker without interrupting the current chat with a surprise dialog.
  useEffect(() => {
    if (!externalError || locked || disabled) return
    setProblem(externalProblem(externalError))
  }, [externalError, locked, disabled])

  const addProject = useCallback(() => {
    setProblem(null)
    setQuery('')
    if (browseInDialog) {
      setOpen(false)
      setBrowseOpen(true)
    } else setView('browse')
  }, [browseInDialog])

  const select = useCallback(
    (dir: string) => {
      onChange(dir)
      setOpen(false)
      setBrowseOpen(false)
      onSelect?.()
    },
    [onChange, onSelect],
  )

  // Validate a dir against the LIVE worker before accepting it — a
  // remembered project may be deleted, on another machine, or denylisted, and
  // even a just-browsed dir can vanish between listing and clicking. Every
  // selection path goes through here so the worker-echoed canonical path is
  // what gets stored.
  const validateAndSelect = useCallback(
    async (raw: string) => {
      const dir = raw.trim().replace(/\/+$/, '') || '/'
      setProblem(null)
      setValidating(dir)
      // Select the canonical resolved dir the worker echoes back, not raw
      // input, so stored projects are stable across symlinks.
      const res = await validateWorkspaceDir(dir)
      if (res.ok) {
        try {
          const project = await upsertSavedFolder(res.path)
          setProjects((current) => withProject(current, project))
          setValidating(null)
          select(res.path)
        } catch (err) {
          setProblem({
            title: "Can't save this folder",
            path: res.path,
            detail: asSentence(errMsg(err)),
          })
          setValidating(null)
        }
        return
      }
      setProblem({
        title: "Can't use this folder",
        path: dir,
        detail: asSentence(res.error),
      })
      setValidating(null)
    },
    [select],
  )

  const forget = useCallback(async (dir: string) => {
    setValidating(dir)
    setProblem(null)
    try {
      await deleteSavedFolder(dir)
      setProjects((current) =>
        current.filter((project) => project.path !== dir),
      )
    } catch (err) {
      setProblem({
        title: "Can't forget this folder",
        path: dir,
        detail: asSentence(errMsg(err)),
      })
    } finally {
      setValidating(null)
    }
  }, [])

  const beginRename = useCallback((project: SavedFolder) => {
    setRenamingPath(project.path)
    setProjectName(project.name)
    setProblem(null)
  }, [])

  const saveProjectName = useCallback(async () => {
    if (!renamingPath) return
    setValidating(renamingPath)
    setProblem(null)
    try {
      const project = await upsertSavedFolder(renamingPath, projectName)
      setProjects((current) => withProject(current, project))
      setRenamingPath(null)
    } catch (err) {
      setProblem({
        title: "Can't rename this folder",
        path: renamingPath,
        detail: asSentence(errMsg(err)),
      })
    } finally {
      setValidating(null)
    }
  }, [projectName, renamingPath])

  const enterWorktrees = useCallback(async () => {
    setView('worktrees')
    setQuery('')
    setWtError(null)
    setWtLoading(true)
    try {
      setWtRows(await listWorktrees())
    } catch (err) {
      setWtError(errMsg(err))
      setWtRows([])
    } finally {
      setWtLoading(false)
    }
  }, [])

  const pickWorktree = useCallback(
    (wt: WorktreeInfo) => {
      // onPick handles claim bookkeeping; the working dir itself goes
      // through the same live-worker validation as every other selection,
      // so the stored path is the worker-echoed canonical one.
      worktrees?.onPick(wt)
      void validateAndSelect(wt.path)
    },
    [worktrees, validateAndSelect],
  )

  const q = query.trim().toLowerCase()
  // The pinned default row replaces any identical catalog row (a user who
  // explicitly picked the default lands it in the catalog too — show it once).
  const filteredProjects = useMemo(
    () =>
      projects.filter(
        (project) =>
          project.path !== defaultDir &&
          (project.name.toLowerCase().includes(q) ||
            project.path.toLowerCase().includes(q)),
      ),
    [projects, q, defaultDir],
  )
  const defaultProject = projects.find((project) => project.path === defaultDir)
  // Two projects with the same name are told apart by their parent folder;
  // everything else stays a bare name so the list reads as a short menu.
  const ambiguousNames = useMemo(() => {
    const counts = new Map<string, number>()
    for (const project of projects) {
      counts.set(project.name, (counts.get(project.name) ?? 0) + 1)
    }
    return new Set(
      [...counts.entries()]
        .filter(([, count]) => count > 1)
        .map(([name]) => name),
    )
  }, [projects])
  const hintFor = (project: SavedFolder): string | undefined =>
    ambiguousNames.has(project.name)
      ? `…/${basename(parentOf(project.path))}`
      : undefined
  const showDefaultRow =
    !!defaultDir &&
    (q === '' ||
      defaultDir.toLowerCase().includes(q) ||
      defaultProject?.name.toLowerCase().includes(q) === true)
  const filteredWorktrees = useMemo(
    () =>
      q
        ? wtRows.filter(
            (w) =>
              w.branch.toLowerCase().includes(q) ||
              w.path.toLowerCase().includes(q) ||
              w.repo_path.toLowerCase().includes(q),
          )
        : wtRows,
    [wtRows, q],
  )

  const severalRepos = useMemo(
    () => new Set(wtRows.map((w) => w.repo_path)).size > 1,
    [wtRows],
  )

  const showProjects = () => {
    setView('projects')
    void refreshProjects()
    setQuery('')
    setProblem(null)
  }

  const onSearchKey = (e: React.KeyboardEvent) => {
    if (e.key !== 'Enter' || !isAbsPath(query) || view !== 'projects') return
    e.preventDefault()
    void validateAndSelect(query)
  }

  const label = value
    ? (projects.find((project) => project.path === value)?.name ??
      basename(value))
    : noProject?.selected
      ? NO_PROJECT_LABEL
      : emptyLabel

  const validationError = problem ? (
    <div className="px-2 pt-1 pb-2">
      <FolderNotice problem={problem} />
    </div>
  ) : null

  if (locked && !embedded) {
    return (
      <span
        className={cn(
          'inline-flex items-center gap-1 px-2 py-1 font-inter text-xs text-ink-faint',
          className,
        )}
        title={value ?? 'no working directory'}
      >
        <FolderGlyph />
        <span className="max-w-40 truncate">{label}</span>
      </span>
    )
  }

  return (
    <div
      className={cn(
        embedded
          ? 'flex h-full min-h-0 min-w-0 w-full flex-col'
          : 'relative inline-flex min-w-0',
        className,
      )}
    >
      {!embedded ? (
        <Tooltip disabled={triggerAppearance !== 'chip'}>
          <TooltipTrigger
            render={
              <Pressable
                ref={triggerRef}
                disabled={disabled}
                aria-label={
                  triggerAppearance === 'default'
                    ? 'working directory'
                    : triggerAppearance === 'action'
                      ? `${value ? 'Change' : 'Choose'} folder, current folder: ${label}`
                      : `select folder, current folder: ${label}`
                }
                aria-haspopup="dialog"
                aria-expanded={open}
                title={
                  triggerAppearance === 'chip'
                    ? undefined
                    : (value ?? 'choose a working directory')
                }
                onClick={() => (open ? setOpen(false) : openPanel())}
                className={cn(
                  triggerAppearance === 'inline'
                    ? 'relative inline-flex min-w-0 h-6.5 items-baseline border-dashed border-b border-ink-faint/50 px-0.5 font-inter font-medium text-ink hover:border-input hover:text-ink'
                    : triggerAppearance === 'chip'
                      ? // A ghost dropdown button: the folder and name read as the
                        // dialog's scope, the caret says it is a choice.
                        'group/chip inline-flex h-8 min-w-0 items-center gap-1.5 rounded-md px-2 font-inter text-sm font-medium transition-colors duration-[var(--motion-duration-control)] hover:bg-surface-hover hover:text-foreground aria-expanded:bg-surface-selected aria-expanded:text-foreground'
                      : triggerAppearance === 'action'
                        ? '-mr-4 inline-flex h-control-touch shrink-0 items-center rounded-md px-4 font-inter text-sm font-medium hover:bg-surface-hover hover:text-ink'
                        : 'inline-flex h-12 min-w-0 items-center gap-2 rounded-sm border border-transparent bg-transparent px-3 font-inter text-base text-ink-faint hover:bg-surface-hover hover:text-ink sm:h-9 sm:text-sm',
                  externalError
                    ? 'text-attention'
                    : value && triggerAppearance !== 'action'
                      ? 'text-ink'
                      : 'text-ink-faint',
                )}
              >
                {triggerAppearance === 'default' ||
                triggerAppearance === 'chip' ? (
                  <FolderGlyph color={color} />
                ) : null}
                <span className="min-w-0 max-w-[18rem] truncate">
                  {triggerAppearance === 'action'
                    ? value
                      ? 'Change…'
                      : 'Choose…'
                    : label}
                </span>
                {triggerAppearance === 'chip' ? (
                  <ChevronDown
                    aria-hidden
                    className="size-4 shrink-0 text-muted-foreground transition-transform duration-[var(--motion-duration-control)] group-aria-expanded/chip:rotate-180"
                  />
                ) : null}
                {triggerAppearance === 'inline' ? (
                  <span
                    className="pointer-events-none absolute top-1/2 left-1/2 size-[max(100%,3rem)] -translate-1/2 pointer-fine:hidden"
                    aria-hidden="true"
                  />
                ) : null}
              </Pressable>
            }
          />
          <TooltipContent side="bottom" align="start">
            {value ? `Folder · ${value}` : 'Choose a folder'}
          </TooltipContent>
        </Tooltip>
      ) : null}

      <DirectoryPickerSurface
        open={open}
        embedded={embedded}
        mobileSheet={mobileSheet}
        onOpenChange={setOpen}
        triggerRef={triggerRef}
        alignToInlineTrigger={triggerAppearance === 'inline'}
        align={popoverAlign}
        heading={view === 'browse' ? 'Add folder' : 'Choose a folder'}
        onBack={view === 'browse' ? showProjects : undefined}
      >
        {/* Only with the worktree worker present. */}
        {worktrees?.enabled && view !== 'browse' ? (
          <div
            role="tablist"
            aria-label="Folders or worktrees"
            className="mx-4 mb-3 flex shrink-0 gap-0.5 rounded-xl border border-edge bg-card p-0.5 md:mx-1 md:mb-1.5 md:rounded-lg"
          >
            <ViewTab selected={view !== 'worktrees'} onSelect={showProjects}>
              Directories
            </ViewTab>
            <ViewTab
              selected={view === 'worktrees'}
              onSelect={() => void enterWorktrees()}
            >
              Worktrees
            </ViewTab>
          </div>
        ) : null}

        {/* FolderBrowser brings its own search. */}
        {view === 'browse' ? null : (
          <SearchField
            // Keyboard-first with a pointer; a sheet never opens the keys.
            autoFocus={!touch}
            value={query}
            onChange={setQuery}
            onKeyDown={onSearchKey}
            placeholder={
              view === 'projects'
                ? 'Search folders or paste a path…'
                : 'Filter worktrees…'
            }
            aria-label={
              view === 'projects'
                ? 'Search folders or paste a path'
                : 'Filter worktrees'
            }
            name="directory-search"
            autoCapitalize="none"
            autoCorrect="off"
            autoComplete="off"
            spellCheck={false}
            className="mx-4 mb-2 shrink-0 md:mx-1 md:mb-1.5"
          />
        )}

        {/* body */}
        {view === 'worktrees' ? (
          <div
            className={cn(
              'min-w-0 overflow-x-hidden overflow-y-auto overscroll-contain px-2 pb-2 md:px-0 md:pb-0',
              embedded || mobileSheet ? 'min-h-0 flex-1' : 'max-h-80',
            )}
          >
            {validationError}
            {wtLoading ? (
              <p role="status" className={NOTE}>
                Loading worktrees…
              </p>
            ) : wtError ? (
              <div className="px-2 py-1">
                <FolderNotice
                  tone="alert"
                  problem={{
                    title: "Can't load worktrees",
                    detail: asSentence(wtError),
                  }}
                />
              </div>
            ) : filteredWorktrees.length > 0 ? (
              filteredWorktrees.map((wt) => (
                <WorktreeRow
                  key={wt.worktree_id}
                  worktree={wt}
                  repo={severalRepos ? basename(wt.repo_path) : null}
                  selected={wt.path === value}
                  disabled={validating !== null}
                  onPick={() => pickWorktree(wt)}
                />
              ))
            ) : (
              <p className={NOTE}>
                {q
                  ? 'No matching worktrees.'
                  : 'No managed worktrees yet. Create one with worktree::create.'}
              </p>
            )}
          </div>
        ) : view === 'projects' ? (
          <div
            className={cn(
              'min-w-0 overflow-x-hidden overflow-y-auto overscroll-contain px-2 pb-2 md:px-0 md:pb-0',
              embedded || mobileSheet ? 'min-h-0 flex-1' : 'max-h-80',
            )}
          >
            {validationError}
            {isAbsPath(query) ? (
              <Pressable
                disabled={validating !== null}
                onClick={() => void validateAndSelect(query)}
                className={cn(
                  ROW,
                  'w-full bg-surface-selected hover:bg-surface-active',
                )}
              >
                <CornerDownLeft className={ROW_ICON} aria-hidden />
                <span className="min-w-0 truncate">
                  Use{' '}
                  <span className="font-mono text-sm md:text-body">
                    {query.trim()}
                  </span>
                </span>
              </Pressable>
            ) : null}

            {projectsLoading && projects.length === 0 ? (
              <p role="status" className={NOTE}>
                Loading folders…
              </p>
            ) : null}

            {noProject && q === '' ? (
              <NoProjectRow
                selected={noProject.selected && !value}
                disabled={validating !== null}
                onSelect={() => {
                  noProject.onSelect()
                  setOpen(false)
                  setBrowseOpen(false)
                  onSelect?.()
                }}
              />
            ) : null}

            {showDefaultRow && defaultDir ? (
              <ProjectRow
                project={
                  defaultProject ?? {
                    path: defaultDir,
                    name: basename(defaultDir),
                    last_used_at: 0,
                  }
                }
                selected={defaultDir === value}
                hint="default"
                touch={touch}
                disabled={validating !== null}
                renaming={renamingPath === defaultDir}
                draftName={projectName}
                onDraftNameChange={setProjectName}
                onSelect={() => void validateAndSelect(defaultDir)}
                onBeginRename={() =>
                  beginRename(
                    defaultProject ?? {
                      path: defaultDir,
                      name: basename(defaultDir),
                      last_used_at: 0,
                    },
                  )
                }
                onCancelRename={() => setRenamingPath(null)}
                onSaveRename={() => void saveProjectName()}
              />
            ) : null}

            {filteredProjects.map((project) => (
              <ProjectRow
                key={project.path}
                project={project}
                selected={project.path === value}
                hint={hintFor(project)}
                touch={touch}
                disabled={validating !== null}
                renaming={renamingPath === project.path}
                draftName={projectName}
                onDraftNameChange={setProjectName}
                onSelect={() => void validateAndSelect(project.path)}
                onBeginRename={() => beginRename(project)}
                onCancelRename={() => setRenamingPath(null)}
                onSaveRename={() => void saveProjectName()}
                onForget={() => void forget(project.path)}
              />
            ))}

            {!projectsLoading &&
            filteredProjects.length === 0 &&
            !showDefaultRow &&
            !(problem && projects.length === 0) &&
            !isAbsPath(query) ? (
              <p className={NOTE}>
                {projects.length === 0
                  ? 'No folders yet. Add one to get started.'
                  : 'No matching folders.'}
              </p>
            ) : null}
          </div>
        ) : (
          <FolderBrowser
            busy={validating !== null}
            problem={problem}
            onUse={(dir) => void validateAndSelect(dir)}
            // The sheet's own header goes back; an embedded page has none.
            onBack={embedded ? showProjects : undefined}
          />
        )}
        {/* Add folder stays under the list, never scrolling away with it. */}
        {view === 'projects' && (
          <div className="mx-2 shrink-0 border-t border-edge pt-1 md:mx-0 md:mt-1">
            <Pressable
              onClick={addProject}
              className={cn(ROW, 'w-full hover:bg-surface-hover')}
            >
              <FolderPlus className={ROW_ICON} aria-hidden />
              <span className="min-w-0 flex-1">Add folder</span>
              {touch ? (
                <ChevronRight
                  className="size-4 shrink-0 text-ink-ghost"
                  aria-hidden
                />
              ) : null}
            </Pressable>
          </div>
        )}
      </DirectoryPickerSurface>

      {browseInDialog ? (
        <OpenFolderPicker
          open={browseOpen}
          onOpenChange={(next) => {
            setBrowseOpen(next)
            // "Add folder" lived in the popover, which is gone.
            if (!next) triggerRef.current?.focus()
          }}
          onAdded={(path) => {
            void refreshProjects()
            select(path)
          }}
        />
      ) : null}
    </div>
  )
}

/** Host picker content inline, in a mobile sheet, or in a desktop popover. */
function DirectoryPickerSurface({
  open,
  embedded,
  mobileSheet,
  onOpenChange,
  triggerRef,
  alignToInlineTrigger,
  align,
  heading,
  onBack,
  children,
}: {
  open: boolean
  embedded: boolean
  mobileSheet: boolean
  onOpenChange: (open: boolean) => void
  triggerRef: RefObject<HTMLButtonElement | null>
  alignToInlineTrigger: boolean
  align: 'start' | 'end'
  /** The sheet's title: "Add folder" while browsing for a new one. */
  heading: string
  /** One level in (browsing): the sheet's header goes back to the list. */
  onBack?: () => void
  children: ReactNode
}) {
  if (embedded) {
    return (
      // biome-ignore lint/a11y/useSemanticElements: this flex surface owns scroll layout and cannot use fieldset's rendering semantics
      <div
        role="group"
        aria-label="Choose a folder"
        className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-transparent"
      >
        {children}
      </div>
    )
  }

  if (mobileSheet) {
    return (
      <BottomSheet open={open} onOpenChange={onOpenChange}>
        <BottomSheetContent
          closeLabel="Close folder picker"
          className="h-[calc(100dvh-1.5rem)]"
        >
          <SheetPage
            title={heading}
            onBack={onBack}
            backLabel="Back to folders"
            contentClassName="flex flex-col overflow-hidden"
          >
            {children}
          </SheetPage>
        </BottomSheetContent>
      </BottomSheet>
    )
  }

  return (
    <Popover open={open} onOpenChange={(next) => onOpenChange(next)}>
      <PopoverContent
        anchor={triggerRef}
        side="top"
        align={alignToInlineTrigger ? 'center' : align}
        sideOffset={8}
        collisionPadding={12}
        sticky
        role="dialog"
        aria-label="Choose a folder"
        className="iii-ui-motion-dropdown max-h-(--available-height) w-85 gap-0 overflow-y-auto overscroll-contain p-1.5"
      >
        {/* The picker's title (D27): the saved folders follow, then Add
 folder to browse for a new one. */}
        <div className="px-2 pt-1 pb-2 font-inter text-body text-ink-faint">
          Choose a folder
        </div>
        <PortalScope>{children}</PortalScope>
      </PopoverContent>
    </Popover>
  )
}
