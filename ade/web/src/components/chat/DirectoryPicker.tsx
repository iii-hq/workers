import {
  AlertCircle,
  Check,
  ChevronDown,
  CornerDownLeft,
  FolderX,
  GitBranch,
  Pencil,
  Plus,
  Search,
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
import { Button } from '@/components/shadcn/button'
import { Popover, PopoverContent } from '@/components/shadcn/popover'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import { Pressable } from '@/components/ui/Pressable'
import { StatusDot } from '@/components/ui/StatusDot'
import { useMediaQuery } from '@/hooks/use-media-query'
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
  lifecycleTone,
  lifecycleToneClass,
  listWorktrees,
  shortWorktreeId,
  type WorktreeInfo,
  worktreeIndicators,
} from '@/lib/worktrees'
import { basename, FolderBrowser, isAbsPath, parentOf } from './FolderBrowser'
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

export interface DirectoryPickerProps {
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
   * sentence, in that sentence's size; `chip` is a small dropdown button (folder, name, caret) for a
   * dialog corner, with a tooltip naming the full path.
   */
  triggerAppearance?: 'default' | 'inline' | 'chip'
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
  /** The row it stands in is hidden: what it has open closes. Its trigger stays
   *  mounted, and what it has begun goes on. */
  hidden?: boolean
  /** Increment to open the picker from outside (the palette). */
  openRequest?: number
}

/** What a chat's folder choice needs, wherever it is offered. */
export type FolderPickerProps = Pick<
  DirectoryPickerProps,
  | 'value'
  | 'onChange'
  | 'externalError'
  | 'defaultDir'
  | 'worktrees'
  | 'noProject'
>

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
    <div
      className={cn(
        'flex min-w-0 items-center gap-1 rounded-md pr-1 hover:bg-surface-hover',
        selected && 'bg-surface-selected hover:bg-surface-active',
      )}
    >
      <Pressable
        disabled={disabled}
        onClick={onSelect}
        data-picker-row=""
        aria-current={selected ? 'true' : undefined}
        className="flex min-h-11 min-w-0 flex-1 items-center gap-3 rounded-md px-3 py-2 text-left md:min-h-8 md:gap-2 md:px-2 md:py-1"
      >
        <FolderX aria-hidden className="size-4 shrink-0 text-ink-faint" />
        <span className="min-w-0 truncate font-inter text-base font-medium text-ink md:text-sm">
          {NO_PROJECT_LABEL}
        </span>
      </Pressable>
      {/* The check's column is kept on every row, so the actions line up. */}
      <span className="flex size-8 shrink-0 items-center justify-center md:size-7">
        {selected ? (
          <Check className="size-4 shrink-0 text-ink" aria-hidden />
        ) : null}
      </span>
    </div>
  )
}

const NO_PROJECT_LABEL = 'No project'

function withProject(
  projects: SavedFolder[],
  project: SavedFolder,
): SavedFolder[] {
  return [
    project,
    ...projects.filter((item) => item.path !== project.path),
  ].sort((a, b) => b.last_used_at - a.last_used_at)
}

/** An input method is still writing: Safari ends it with an Enter that says
 *  nothing but its key code. */
const isComposing = (e: React.KeyboardEvent) =>
  e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229

/** Its folder is there, and nobody is landing it. */
const isPickable = (worktree: WorktreeInfo) =>
  worktree.lifecycle !== 'orphaned' && worktree.lifecycle !== 'landing'

/** Recent-project entry with selection, inline renaming, and optional removal. */
function ProjectRow({
  project,
  selected,
  hint,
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
  if (renaming) {
    return (
      <form
        className="flex min-h-11 min-w-0 items-center gap-2 rounded-md bg-surface-selected p-1 md:min-h-8 md:p-1"
        onSubmit={(event) => {
          event.preventDefault()
          onSaveRename()
        }}
      >
        <FolderGlyph />
        <input
          // biome-ignore lint/a11y/noAutofocus: rename starts from an explicit pointer/keyboard action
          autoFocus
          name="project-name"
          aria-label={`name for ${project.path}`}
          value={draftName}
          onChange={(event) => onDraftNameChange(event.target.value)}
          className="min-w-0 flex-1 rounded-sm border border-input bg-transparent px-2 py-1.5 font-inter text-base text-ink outline-none dark:bg-input/30 focus-visible:ring-3 focus-visible:ring-ring/50 md:py-1 md:text-sm"
        />
        <Button
          variant="quiet"
          size="icon-sm"
          type="submit"
          disabled={disabled}
          aria-label={`save name for ${project.path}`}
          className="relative"
        >
          <Check className="size-4 shrink-0" aria-hidden />
          <span
            className="pointer-events-none absolute top-1/2 left-1/2 size-[max(100%,3rem)] -translate-1/2 pointer-fine:hidden"
            aria-hidden="true"
          />
        </Button>
        <Button
          variant="quiet"
          size="icon-sm"
          onClick={onCancelRename}
          aria-label="cancel rename"
          className="relative"
        >
          <X className="size-4 shrink-0" aria-hidden />
          <span
            className="pointer-events-none absolute top-1/2 left-1/2 size-[max(100%,3rem)] -translate-1/2 pointer-fine:hidden"
            aria-hidden="true"
          />
        </Button>
      </form>
    )
  }

  return (
    <div
      className={cn(
        'group flex min-w-0 items-center gap-1 rounded-md pr-1 hover:bg-surface-hover',
        selected && 'bg-surface-selected hover:bg-surface-active',
      )}
    >
      <Pressable
        disabled={disabled}
        onClick={onSelect}
        data-picker-row=""
        aria-current={selected ? 'true' : undefined}
        className="flex min-h-11 min-w-0 flex-1 items-center gap-3 rounded-md px-3 py-2 text-left md:min-h-8 md:gap-2 md:px-2 md:py-1"
        title={project.path}
      >
        <FolderGlyph />
        <span className="flex min-w-0 flex-1 items-baseline gap-2 font-inter text-base md:text-sm">
          <span className="min-w-0 truncate font-medium text-ink">
            {project.name}
          </span>
          {hint ? (
            <span className="min-w-0 truncate text-ink-faint">{hint}</span>
          ) : null}
        </span>
      </Pressable>
      {/* Rename and forget wait for the row's hover or focus where a
          pointer aims; on a phone they always show. */}
      <span className="flex shrink-0 items-center gap-1 md:opacity-0 md:group-focus-within:opacity-100 md:group-hover:opacity-100">
        <Button
          variant="quiet"
          size="icon-sm"
          aria-label={`rename ${project.name}`}
          title="rename folder"
          onClick={onBeginRename}
          className="relative"
        >
          <span
            className="pointer-events-none absolute top-1/2 left-1/2 size-[max(100%,3rem)] -translate-1/2 pointer-fine:hidden"
            aria-hidden="true"
          />
          <Pencil className="size-4 shrink-0" aria-hidden />
        </Button>
        {onForget ? (
          <Button
            variant="quiet"
            size="icon-sm"
            aria-label={`forget ${project.name}`}
            title="forget this folder"
            onClick={onForget}
            className="relative"
          >
            <span
              className="pointer-events-none absolute top-1/2 left-1/2 size-[max(100%,3rem)] -translate-1/2 pointer-fine:hidden"
              aria-hidden="true"
            />
            <X className="size-4 shrink-0" aria-hidden />
          </Button>
        ) : (
          // A row that cannot be forgotten keeps the slot, so every
          // rename button sits in one column.
          <span
            aria-hidden
            className="size-control-sm shrink-0 pointer-coarse:size-control-touch"
          />
        )}
      </span>
      {/* The check's column is kept on every row, so the actions line up. */}
      <span className="flex size-8 shrink-0 items-center justify-center md:size-7">
        {selected ? (
          <Check className="size-4 shrink-0 text-ink" aria-hidden />
        ) : null}
      </span>
    </div>
  )
}

// Re-exported for existing consumers/tests; canonical home is lib/working-dir.
export {
  WORKSPACE_LIST_FUNCTION_ID,
  WORKSPACE_ROOTS_FUNCTION_ID,
  WORKSPACE_VALIDATE_FUNCTION_ID,
}

/** A new chat shows two pickers, in its headline and at the composer: a folder
 *  renamed in one has its new name in the other. */
const renameListeners = new Set<(project: SavedFolder) => void>()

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
  hidden = false,
  openRequest,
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
  const [error, setError] = useState<string | null>(null)
  const [validating, setValidating] = useState<string | null>(null)
  // worktrees state
  const [wtRows, setWtRows] = useState<WorktreeInfo[]>([])
  const [wtLoading, setWtLoading] = useState(false)
  const [wtError, setWtError] = useState<string | null>(null)
  const triggerRef = useRef<HTMLButtonElement>(null)
  const searchRef = useRef<HTMLInputElement>(null)
  const mobileSheet = useMediaQuery('(max-width: 767px)')
  const browseInDialog = !embedded && !mobileSheet

  const refreshProjects = useCallback(async () => {
    setProjectsLoading(true)
    try {
      setProjects(await listSavedFolders())
    } catch (err) {
      setError(`can't load folders — ${errMsg(err)}`)
    } finally {
      setProjectsLoading(false)
    }
  }, [])

  const openPanel = useCallback(() => {
    setView('projects')
    setQuery('')
    setRenamingPath(null)
    setError(externalError ?? null)
    setOpen(true)
    void refreshProjects()
  }, [externalError, refreshProjects])

  // Drawn elsewhere, it would stay where the row is gone.
  useEffect(() => {
    if (!hidden) return
    setOpen(false)
    setBrowseOpen(false)
  }, [hidden])

  const handledOpenRequest = useRef(openRequest)
  useEffect(() => {
    if (handledOpenRequest.current === openRequest) return
    handledOpenRequest.current = openRequest
    if (openRequest !== undefined && !disabled) openPanel()
  }, [openRequest, disabled, openPanel])

  useEffect(() => {
    void refreshProjects()
  }, [refreshProjects])

  useEffect(() => {
    if (!embedded) return
    setView('projects')
    setQuery('')
    setRenamingPath(null)
    setError(externalError ?? null)
    void refreshProjects()
  }, [embedded, externalError, refreshProjects])

  // Keep an externally detected error available for an explicitly opened
  // picker without interrupting the current chat with a surprise dialog.
  useEffect(() => {
    if (!externalError || locked || disabled) return
    setError(externalError)
  }, [externalError, locked, disabled])

  const addProject = useCallback(() => {
    setError(null)
    setQuery('')
    if (browseInDialog) {
      setOpen(false)
      setBrowseOpen(true)
    } else setView('browse')
  }, [browseInDialog])

  const select = useCallback(
    (dir: string) => {
      onChange(dir)
      // The row that was picked lost the focus while it was being checked, so
      // closing would leave it nowhere.
      triggerRef.current?.focus()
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
    async (raw: string, worktree?: WorktreeInfo) => {
      const dir = raw.trim().replace(/\/+$/, '') || '/'
      setError(null)
      setValidating(dir)
      // Select the canonical resolved dir the worker echoes back, not raw
      // input, so stored projects are stable across symlinks.
      const res = await validateWorkspaceDir(dir)
      if (res.ok && worktree) {
        // One chat's place to work, not a folder the next chat starts in.
        // Claimed first, under the path the chat will have.
        worktrees?.onPick({ ...worktree, path: res.path })
        setValidating(null)
        select(res.path)
        return
      }
      if (res.ok) {
        try {
          const project = await upsertSavedFolder(res.path)
          setProjects((current) => withProject(current, project))
          setValidating(null)
          select(res.path)
        } catch (err) {
          setError(`can't save this folder — ${errMsg(err)}`)
          setValidating(null)
        }
        return
      }
      setError(`can't use ${dir} — ${res.error}`)
      setValidating(null)
      // The row that was chosen lost the focus while it was being checked.
      if (!mobileSheet) searchRef.current?.focus()
    },
    [select, worktrees, mobileSheet],
  )

  const forget = useCallback(async (dir: string) => {
    setValidating(dir)
    setError(null)
    try {
      await deleteSavedFolder(dir)
      setProjects((current) =>
        current.filter((project) => project.path !== dir),
      )
    } catch (err) {
      setError(`can't remove this folder — ${errMsg(err)}`)
    } finally {
      setValidating(null)
    }
  }, [])

  useEffect(() => {
    const hear = (project: SavedFolder) =>
      setProjects((current) => withProject(current, project))
    renameListeners.add(hear)
    return () => {
      renameListeners.delete(hear)
    }
  }, [])

  const beginRename = useCallback((project: SavedFolder) => {
    setRenamingPath(project.path)
    setProjectName(project.name)
    setError(null)
  }, [])

  const saveProjectName = useCallback(async () => {
    if (!renamingPath) return
    setValidating(renamingPath)
    setError(null)
    try {
      const project = await upsertSavedFolder(renamingPath, projectName)
      for (const hear of renameListeners) hear(project)
      setRenamingPath(null)
    } catch (err) {
      setError(`can't rename this folder — ${errMsg(err)}`)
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
    // Through the same live-worker validation as every other selection, so
    // the stored path is the worker-echoed canonical one.
    (wt: WorktreeInfo) => void validateAndSelect(wt.path, wt),
    [validateAndSelect],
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

  /* Enter takes the pasted path, else the first match. Nothing without a
     query: the first row is then only the first, not what was looked for. */
  const onSearchKey = (e: React.KeyboardEvent) => {
    if (e.key !== 'Enter' || isComposing(e)) return
    if (view === 'worktrees') {
      const worktree = filteredWorktrees.find(isPickable)
      if (!q || !worktree) return
      e.preventDefault()
      pickWorktree(worktree)
      return
    }
    const first = showDefaultRow ? defaultDir : filteredProjects[0]?.path
    const dir = isAbsPath(query) ? query : q ? first : undefined
    if (!dir) return
    e.preventDefault()
    void validateAndSelect(dir)
  }

  /* The arrows walk from the search field through the rows and back; a key
     that writes goes on writing in the field. */
  const onListKey = (e: React.KeyboardEvent<HTMLElement>) => {
    const target = e.target as HTMLElement
    const field = e.currentTarget.querySelector<HTMLElement>(
      '[data-picker-search]',
    )
    const rows = [
      ...e.currentTarget.querySelectorAll<HTMLButtonElement>(
        '[data-picker-row]:not(:disabled)',
      ),
    ]
    const at = rows.indexOf(target as HTMLButtonElement)
    if (!field || (at < 0 && target !== field)) return
    if (isComposing(e) || e.metaKey || e.ctrlKey || e.altKey) return
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault()
      const next = at + (e.key === 'ArrowDown' ? 1 : -1)
      if (next >= -1 && next < rows.length) (rows[next] ?? field).focus()
    } else if (at >= 0 && e.key.length === 1 && e.key !== ' ') {
      field.focus()
    }
  }

  const label = value
    ? (projects.find((project) => project.path === value)?.name ??
      basename(value))
    : noProject?.selected
      ? NO_PROJECT_LABEL
      : emptyLabel

  const validationError = error ? (
    <div className="mb-2 flex items-start gap-2 rounded-md bg-warn-muted px-3 py-2 font-inter text-base text-warn md:text-xs">
      <AlertCircle className="size-4 shrink-0" aria-hidden />
      <span className="min-w-0 [overflow-wrap:anywhere]">{error}</span>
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
          : 'relative inline-flex min-w-0 max-w-full',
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
                    : triggerAppearance === 'inline'
                      ? label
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
                    ? 'relative inline-flex min-w-0 max-w-full items-baseline rounded-sm font-inter font-medium text-ink underline-offset-4 hover:underline aria-expanded:underline pointer-coarse:min-h-11 pointer-coarse:items-center'
                    : triggerAppearance === 'chip'
                      ? // A ghost dropdown button: the folder and name read as the
                        // dialog's scope, the caret says it is a choice.
                        'group/chip inline-flex h-8 min-w-0 items-center gap-1.5 rounded-md px-2 font-inter text-sm font-medium transition-colors duration-[var(--motion-duration-control)] hover:bg-surface-hover hover:text-foreground aria-expanded:bg-surface-selected aria-expanded:text-foreground'
                      : 'inline-flex h-12 min-w-0 items-center gap-2 rounded-sm border border-transparent bg-transparent px-3 font-inter text-base text-ink-faint hover:bg-surface-hover hover:text-ink sm:h-9 sm:text-sm',
                  externalError
                    ? 'text-warn'
                    : value
                      ? 'text-ink'
                      : 'text-ink-faint',
                )}
              >
                {triggerAppearance !== 'inline' ? (
                  <FolderGlyph color={color} />
                ) : null}
                <span
                  dir="auto"
                  className={cn(
                    'min-w-0 truncate',
                    triggerAppearance !== 'inline' && 'max-w-[18rem]',
                  )}
                >
                  {label}
                </span>
                {triggerAppearance === 'chip' ? (
                  <ChevronDown
                    aria-hidden
                    className="size-4 shrink-0 text-muted-foreground transition-transform duration-[var(--motion-duration-control)] group-aria-expanded/chip:rotate-180"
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
      >
        {/* biome-ignore lint/a11y/noStaticElementInteractions: only moves the focus between the controls inside */}
        <div role="presentation" className="contents" onKeyDown={onListKey}>
          {/* section tabs (only with the worktree worker present) */}
          {worktrees?.enabled ? (
            <div
              role="tablist"
              className="mx-4 mb-3 flex shrink-0 gap-1 rounded-md bg-surface p-1 font-inter text-base md:mx-0 md:mb-1 md:p-0.5 md:text-xs"
            >
              <Pressable
                role="tab"
                aria-selected={view !== 'worktrees'}
                onClick={() => {
                  setView('projects')
                  void refreshProjects()
                  setQuery('')
                  setError(null)
                }}
                className={cn(
                  'min-h-12 flex-1 rounded-sm px-3 py-2 md:min-h-7 md:py-1',
                  view !== 'worktrees'
                    ? 'bg-panel-raised text-ink ring-1 ring-edge'
                    : 'text-ink-faint hover:bg-surface-active hover:text-ink',
                )}
              >
                directories
              </Pressable>
              <Pressable
                role="tab"
                aria-selected={view === 'worktrees'}
                onClick={() => void enterWorktrees()}
                className={cn(
                  'min-h-12 flex-1 rounded-sm px-3 py-2 md:min-h-7 md:py-1',
                  view === 'worktrees'
                    ? 'bg-panel-raised text-ink ring-1 ring-edge'
                    : 'text-ink-faint hover:bg-surface-active hover:text-ink',
                )}
              >
                worktrees
              </Pressable>
            </div>
          ) : null}

          {/* search — a boxed field on the mobile sheet, a bare line with a
 magnifier on desktop where the popover itself is the box;
 FolderBrowser brings its own */}
          {view === 'browse' ? null : (
            <div className="mx-4 mb-2 flex min-h-11 shrink-0 items-center gap-2 rounded-md bg-surface px-3 py-2 focus-within:ring-3 focus-within:ring-ring/50 md:mx-0 md:mb-1 md:min-h-8 md:rounded-none md:border-b md:border-border md:bg-transparent md:px-2 md:py-1 md:focus-within:ring-0">
              <Search className="size-4 shrink-0 text-ink-ghost" aria-hidden />
              <input
                // biome-ignore lint/a11y/noAutofocus: desktop popovers keep keyboard-first filtering; mobile avoids opening the keyboard on entry
                autoFocus={!mobileSheet}
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                onKeyDown={onSearchKey}
                placeholder={
                  view === 'projects'
                    ? 'Search folders or paste a path…'
                    : 'Filter worktrees…'
                }
                aria-label="search folders and directories"
                name="directory-search"
                ref={searchRef}
                data-picker-search=""
                className="min-w-0 flex-1 bg-transparent text-base text-ink placeholder:text-ink-ghost focus:outline-none md:text-sm"
              />
            </div>
          )}

          {/* body */}
          {view === 'worktrees' ? (
            <div
              className={cn(
                'min-w-0 space-y-0.5 overflow-x-hidden overflow-y-auto overscroll-contain px-4 pb-2 md:px-0',
                embedded || mobileSheet ? 'min-h-0 flex-1' : 'max-h-55',
              )}
            >
              {validationError}
              {wtLoading ? (
                <div className="rounded-md bg-surface px-3 py-4 font-inter text-base text-ink-faint md:text-xs">
                  Loading worktrees…
                </div>
              ) : wtError ? (
                <div className="flex items-start gap-2 rounded-md bg-warn-muted px-3 py-3 font-inter text-base text-warn md:text-xs">
                  <AlertCircle className="size-4 shrink-0" aria-hidden />
                  <span className="min-w-0 [overflow-wrap:anywhere]">
                    {wtError}
                  </span>
                </div>
              ) : filteredWorktrees.length > 0 ? (
                filteredWorktrees.map((wt) => {
                  const tone = lifecycleTone(wt.lifecycle)
                  const { dirty, ahead } = worktreeIndicators(wt.status)
                  const orphaned = wt.lifecycle === 'orphaned'
                  const landing = wt.lifecycle === 'landing'
                  return (
                    <Pressable
                      key={wt.worktree_id}
                      disabled={orphaned || landing}
                      onClick={() => pickWorktree(wt)}
                      data-picker-row=""
                      title={
                        orphaned
                          ? `${wt.path} — directory is missing`
                          : landing
                            ? `${wt.path} — land in progress; not retargetable`
                            : `${wt.path} — claim and use this worktree`
                      }
                      className="flex min-h-11 w-full items-center gap-3 rounded-md px-3 py-2 text-left hover:bg-surface-hover md:min-h-9 md:gap-2 md:py-1.5"
                    >
                      <GitBranch
                        className="size-4 shrink-0 text-ink-faint"
                        aria-hidden
                      />
                      <span className="flex min-w-0 flex-1 items-center gap-1.5 font-inter text-base md:text-sm">
                        <span className="truncate text-ink">{wt.branch}</span>
                        <span className="shrink-0 rounded-sm bg-surface px-1.5 py-0.5 font-mono text-xs text-ink-faint tabular-nums">
                          {shortWorktreeId(wt.worktree_id)}
                        </span>
                        {dirty ? (
                          <span
                            className="shrink-0 text-warn"
                            title="uncommitted changes"
                          >
                            *
                          </span>
                        ) : null}
                        {ahead > 0 ? (
                          <span
                            className="shrink-0 text-xs text-ink-faint tabular-nums"
                            title={`${ahead} commit(s) ahead of base`}
                          >
                            +{ahead}
                          </span>
                        ) : null}
                      </span>
                      <span className="flex shrink-0 items-center gap-1.5 font-inter text-sm md:text-xs">
                        {wt.session_id ? (
                          <span
                            className="max-w-20 truncate text-ink-faint"
                            title={`claimed by ${wt.session_id}`}
                          >
                            {wt.session_id}
                          </span>
                        ) : null}
                        {wt.lifecycle !== 'active' ? (
                          <span
                            className={cn(
                              'flex items-center gap-1',
                              lifecycleToneClass[tone],
                            )}
                          >
                            <StatusDot
                              tone={tone}
                              pulse={wt.lifecycle === 'landing'}
                            />
                            {wt.lifecycle}
                          </span>
                        ) : null}
                      </span>
                    </Pressable>
                  )
                })
              ) : (
                <div className="rounded-md bg-surface px-3 py-4 font-inter text-base text-ink-faint md:text-xs">
                  {q
                    ? 'No matching worktrees.'
                    : 'No managed worktrees yet. Create one with worktree::create.'}
                </div>
              )}
            </div>
          ) : view === 'projects' ? (
            <div
              className={cn(
                'min-w-0 space-y-0.5 overflow-x-hidden overflow-y-auto overscroll-contain px-4 pb-2 md:px-0',
                embedded || mobileSheet ? 'min-h-0 flex-1' : 'max-h-55',
              )}
            >
              {validationError}
              {isAbsPath(query) ? (
                <Pressable
                  disabled={validating !== null}
                  onClick={() => void validateAndSelect(query)}
                  data-picker-row=""
                  className="flex min-h-11 w-full items-center gap-3 rounded-md bg-surface-selected px-3 py-2 text-left font-inter text-base text-ink hover:bg-surface-active md:min-h-9 md:gap-2 md:py-1.5 md:text-sm"
                >
                  <CornerDownLeft className="size-4 shrink-0" aria-hidden />
                  <span className="truncate font-mono">Use {query.trim()}</span>
                </Pressable>
              ) : null}

              {projectsLoading ? (
                <div className="rounded-md bg-surface px-3 py-4 font-inter text-base text-ink-faint md:text-xs">
                  Loading folders…
                </div>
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

              {filteredProjects.map((project) => {
                const isSelected = project.path === value
                return (
                  <ProjectRow
                    key={project.path}
                    project={project}
                    selected={isSelected}
                    hint={hintFor(project)}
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
                )
              })}

              {!projectsLoading &&
              filteredProjects.length === 0 &&
              !showDefaultRow &&
              !isAbsPath(query) ? (
                <div className="rounded-md bg-surface px-3 py-4 font-inter text-base text-ink-faint md:text-xs">
                  {projects.length === 0
                    ? 'No folders yet.'
                    : 'No matching folders.'}{' '}
                  Add one to get started.
                </div>
              ) : null}
            </div>
          ) : (
            <FolderBrowser
              wide={false}
              keyboard={false}
              busy={validating !== null}
              error={error}
              onUse={(dir) => void validateAndSelect(dir)}
              onBack={() => {
                setView('projects')
                void refreshProjects()
                setQuery('')
                setError(null)
              }}
            />
          )}
          {/* Add folder stays under the list, never scrolling away with it. */}
          {view === 'projects' && (
            <div className="mx-4 mt-1 shrink-0 border-t border-border pt-1 md:mx-0">
              <Pressable
                onClick={addProject}
                data-picker-row=""
                className="flex min-h-11 w-full items-center gap-3 rounded-md px-3 py-2 text-left font-inter text-base font-medium text-ink hover:bg-surface-hover md:min-h-8 md:gap-2 md:px-2 md:py-1 md:text-sm"
              >
                <Plus className="size-4 shrink-0 text-ink-faint" aria-hidden />
                Add folder
              </Pressable>
            </div>
          )}
        </div>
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
          heading={heading}
          closeLabel="Close folder picker"
          className="h-[min(36rem,calc(100dvh-1.5rem))]"
        >
          <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
            {children}
          </div>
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
        className="iii-ui-motion-dropdown max-h-(--available-height) w-[min(320px,calc(100vw-24px))] gap-0 overflow-y-auto overscroll-contain p-1"
      >
        {/* The picker's title (D27): the saved folders follow, then Add
 folder to browse for a new one. */}
        <div className="px-2 pt-1.5 pb-1 font-inter text-xs font-medium text-ink-faint">
          Choose a folder
        </div>
        <PortalScope>{children}</PortalScope>
      </PopoverContent>
    </Popover>
  )
}
