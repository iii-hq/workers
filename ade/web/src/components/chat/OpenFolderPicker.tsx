import {
  ChevronRight,
  Folder,
  FolderGit2,
  FolderPlus,
  History,
  Loader2,
  X,
} from '@iii-workers/icons'
import {
  type KeyboardEvent,
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import { Dialog, DialogClose } from '@/components/shadcn/dialog'
import {
  PanelDialogContent,
  PanelDialogDescription,
  PanelDialogTitle,
} from '@/components/ui/FormDialog'
import { IconButton } from '@/components/ui/IconButton'
import { KeyHint } from '@/components/ui/KeyHint'
import { Pressable } from '@/components/ui/Pressable'
import {
  DESKTOP_POINTER_QUERY,
  MOBILE_LAYOUT_QUERY,
  useMediaQuery,
} from '@/hooks/use-media-query'
import {
  listSavedFolders,
  type SavedFolder,
  upsertSavedFolder,
} from '@/lib/backend/folders'
import { getIiiClient } from '@/lib/iii-client'
import { bindingMatchesEvent } from '@/lib/keybindings/bindings'
import {
  cachedProjectIndex,
  expandHome,
  type FolderListing,
  type IndexedFolder,
  listFolder,
  loadProjectIndex,
  type ProjectIndex,
  rankFolders,
  tildify,
} from '@/lib/project-index'
import { cn } from '@/lib/utils'
import { errMsg, validateWorkspaceDir } from '@/lib/working-dir'
import { KeyboardLift } from './ChatSheet'
import { basename, parentOf } from './FolderBrowser'
import { asSentence, FolderNotice, type FolderProblem } from './FolderNotice'

// viewport: phone chrome — the sm utilities here are the dialog's
// phone-vs-desktop presentation (sheet, touch sizes, 16px text), not pane
// layout; see viewport-breakpoint-conformance.test.ts.

interface OpenFolderPickerProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** The worker-echoed canonical path of the folder just added. */
  onAdded: (path: string) => void
}

interface Row {
  path: string
  name: string
  git: boolean
  /** Show the parent folder beside the name (rows from outside the listing). */
  showWhere?: boolean
  /** A saved folder (`harness::folders`): a destination, a click adds it. */
  saved?: boolean
  ranges?: Array<[number, number]>
}

interface Section {
  id: string
  label: string | null
  rows: Row[]
}

const RECENT_CHIPS = 4
/** New folder in the listed folder. Finder's ⇧⌘N opens Chrome's incognito
 window and can't be caught, so it is ⌥⌘N here. */
const NEW_FOLDER_BINDING = 'Mod+Alt+N'
const HOME_REPOS = 6
const ELSEWHERE = 6
const SEARCH_LIMIT = 30

const isPathText = (text: string) =>
  text.startsWith('/') || text.startsWith('~')

/** No row highlighted: the field's own folder is the target. */
const NONE = -1

/**
 * The highlight a field value starts with. A path that ends in `/` names
 * a folder outright (`~/code/app/`, typed or Tab-completed), so nothing
 * under it is highlighted; anything else narrows the listing and leads
 * with the best match.
 */
const highlightFor = (text: string) =>
  isPathText(text) && text.endsWith('/') ? NONE : 0

/**
 * "Add folder": a path field first, the way Finder's Go to Folder and a
 * shell prompt work, with the folder it points at listed underneath.
 *
 * - The field holds a path (`~/conductor/repos/`). Typing narrows the
 *  folder's children and the best completion shows as ghost text, fish
 *  style; Tab or → takes it, Backspace over a `/` climbs a level. A
 *  path that ends in `/` names its folder: nothing under it is
 *  highlighted, so Add folder adds that folder, not its first child.
 * - The listing under it is that folder: repositories first, each row
 *  opens on click and offers Add, the way Vercel's Import repository
 *  list does. A name that isn't in the folder is looked up across the
 *  background index (`lib/project-index`) under "Elsewhere".
 * - It opens on the saved folders (`harness::folders`), most recent first:
 *  one click adds. Typing `~/` or `/` browses, a name searches; with no
 *  saved folder it opens at home. While browsing, the saved folders sit
 *  as chips above the listing.
 * - The footer always names the folder Add folder will add.
 *
 * Adding validates the folder with the shell worker and remembers it as a
 * project before `onAdded` fires with the canonical path.
 */
export function OpenFolderPicker({
  open,
  onOpenChange,
  onAdded,
}: OpenFolderPickerProps) {
  const pointerFine = useMediaQuery(DESKTOP_POINTER_QUERY)
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const popupRef = useRef<HTMLDivElement>(null)
  const [text, setText] = useState('')
  const [index, setIndex] = useState<ProjectIndex | null>(cachedProjectIndex)
  const [recent, setRecent] = useState<SavedFolder[]>([])
  const [savedLoaded, setSavedLoaded] = useState(false)
  const [listings, setListings] = useState<
    Record<string, FolderListing | { error: string }>
  >({})
  // The highlighted row, or NONE: the field names a whole folder (it ends in
  // `/`) and that folder, not its first child, is what Add folder adds.
  const [active, setActive] = useState(0)
  const [busyPath, setBusyPath] = useState<string | null>(null)
  const [problem, setProblem] = useState<FolderProblem | null>(null)
  const inputRef = useRef<HTMLInputElement>(null)
  const listRef = useRef<HTMLDivElement>(null)
  // New folder: the name being typed in the listing's inline row (null when
  // the row is closed), and whether the mkdir is in flight.
  const [newFolder, setNewFolder] = useState<string | null>(null)
  const [creating, setCreating] = useState(false)

  const home = index?.home ?? null
  const known = useMemo(
    () => new Map((index?.folders ?? []).map((f) => [f.path, f])),
    [index],
  )

  // Each open starts on the saved folders, fresh from the engine; with none
  // it starts at home. A cached index paints at once and a stale one is
  // swapped in when its crawl lands.
  useEffect(() => {
    if (!open) return
    setText('')
    setActive(0)
    setProblem(null)
    setListings({})
    setNewFolder(null)
    setSavedLoaded(false)
    let live = true
    let home = cachedProjectIndex()?.home ?? null
    let saved: SavedFolder[] | null = null
    // Untouched and nothing saved: browse home, as before folders existed.
    const settle = () => {
      if (!live || saved === null || saved.length > 0 || !home) return
      setText((t) => (t === '' ? '~/' : t))
    }
    listSavedFolders().then(
      (folders) => {
        if (!live) return
        saved = folders
        setRecent(folders)
        setSavedLoaded(true)
        settle()
      },
      () => {
        if (!live) return
        saved = []
        setSavedLoaded(true)
        settle()
      },
    )
    loadProjectIndex().then(
      (next) => {
        if (!live) return
        setIndex(next)
        if (next.home) home = next.home
        settle()
      },
      () => undefined,
    )
    return () => {
      live = false
    }
  }, [open])

  // The field, split into the folder it names and the segment being typed.
  const pathMode = isPathText(text)
  const expanded = pathMode ? expandHome(text, home) : ''
  const cut = expanded.lastIndexOf('/')
  const dir = pathMode ? (cut <= 0 ? '/' : expanded.slice(0, cut)) : null
  const segment = pathMode ? expanded.slice(cut + 1) : text.trim()

  useEffect(() => {
    if (!open || !dir || listings[dir]) return
    let live = true
    listFolder(dir, known).then(
      (listing) =>
        live && setListings((current) => ({ ...current, [dir]: listing })),
      (err) =>
        live &&
        setListings((current) => ({
          ...current,
          [dir]: { error: errMsg(err) },
        })),
    )
    return () => {
      live = false
    }
  }, [open, dir, listings, known])

  const listing = dir ? listings[dir] : undefined
  const folderListing = listing && 'folders' in listing ? listing : null
  const listingError = listing && 'error' in listing ? listing.error : null

  const sections: Section[] = useMemo(() => {
    const s = segment.toLowerCase()
    const pool = new Map<string, IndexedFolder>()
    for (const p of recent) {
      pool.set(p.path, {
        path: p.path,
        name: p.name || basename(p.path),
        git: known.get(p.path)?.git ?? false,
      })
    }
    for (const f of index?.folders ?? [])
      if (!pool.has(f.path)) pool.set(f.path, f)

    if (!pathMode) {
      // Nothing typed: the saved folders, the picker's top level.
      if (!s)
        return recent.length
          ? [
              {
                id: 'saved',
                label: null,
                rows: recent.map((p) => ({
                  path: p.path,
                  name: p.name || basename(p.path),
                  git: known.get(p.path)?.git ?? false,
                  showWhere: true,
                  saved: true,
                })),
              },
            ]
          : []
      const matches = rankFolders([...pool.values()], s).slice(0, SEARCH_LIMIT)
      return [
        {
          id: 'search',
          label: null,
          rows: matches.map(({ folder, ranges }) => ({
            ...folder,
            showWhere: true,
            ranges,
          })),
        },
      ]
    }

    if (!folderListing) return []
    const children = folderListing.folders
      .filter((f) => !f.name.startsWith('.') || s.startsWith('.'))
      .map((f) => ({ ...f, git: f.git || (known.get(f.path)?.git ?? false) }))
    const starts = children.filter((f) => f.name.toLowerCase().startsWith(s))
    const contains = s
      ? children.filter(
          (f) =>
            !f.name.toLowerCase().startsWith(s) &&
            f.name.toLowerCase().includes(s),
        )
      : []
    const here = [...starts, ...contains]
      // Repositories lead: they are what people come here to add.
      .sort((a, b) => Number(b.git) - Number(a.git))
      .map((f) => {
        const at = f.name.toLowerCase().indexOf(s)
        return {
          ...f,
          ranges:
            s && at >= 0
              ? ([[at, at + s.length]] as Array<[number, number]>)
              : undefined,
        }
      })
    const out: Section[] = []

    // Home with nothing typed: the repositories the crawl found come first.
    if (!s && dir === home) {
      const repos = [...pool.values()]
        // Repos inside hidden folders (a tool's scratch space) are noise.
        .filter(
          (f) => f.git && parentOf(f.path) !== dir && !f.path.includes('/.'),
        )
        .sort((a, b) => a.name.localeCompare(b.name))
        .slice(0, HOME_REPOS)
      if (repos.length) {
        out.push({
          id: 'repos',
          label: 'Repositories',
          rows: repos.map((f) => ({ ...f, showWhere: true })),
        })
      }
    }
    if (here.length) {
      out.push({
        id: 'here',
        label: out.length ? `In ${tildify(dir ?? '/', home)}` : null,
        rows: here,
      })
    }
    // A name the folder doesn't have may live somewhere else.
    if (s && !s.startsWith('.')) {
      const inHere = new Set(here.map((r) => r.path))
      const elsewhere = rankFolders([...pool.values()], s)
        .filter(({ folder }) => !inHere.has(folder.path))
        .slice(0, ELSEWHERE)
      if (elsewhere.length) {
        out.push({
          id: 'elsewhere',
          label: 'Elsewhere',
          rows: elsewhere.map(({ folder, ranges }) => ({
            ...folder,
            showWhere: true,
            ranges,
          })),
        })
      }
    }
    return out
  }, [segment, recent, index, known, pathMode, folderListing, dir, home])

  const rows = useMemo(() => sections.flatMap((s) => s.rows), [sections])
  const activeIndex = rows.length ? Math.min(active, rows.length - 1) : -1
  const activeRow = activeIndex >= 0 ? rows[activeIndex] : null

  // Ghost completion: the first child whose name starts with the segment.
  const ghostFor =
    pathMode && segment && folderListing
      ? folderListing.folders.find((f) =>
          f.name.toLowerCase().startsWith(segment.toLowerCase()),
        )
      : undefined
  const ghost = ghostFor ? `${ghostFor.name.slice(segment.length)}/` : ''

  /** The folder "Add folder" adds right now. */
  const target = activeRow?.path ?? (pathMode && !segment ? dir : null)

  // biome-ignore lint/correctness/useExhaustiveDependencies: follow the highlight as it moves
  useEffect(() => {
    listRef.current
      ?.querySelector('[data-active="true"]')
      ?.scrollIntoView({ block: 'nearest' })
  }, [activeIndex, rows])

  // A refused folder hands the keyboard back to the field.
  useEffect(() => {
    if (open && busyPath === null && pointerFine) inputRef.current?.focus()
  }, [open, busyPath, pointerFine])

  const add = useCallback(
    async (raw: string | null) => {
      if (!raw || busyPath) return
      const path = raw.trim().replace(/\/+$/, '') || '/'
      setProblem(null)
      setBusyPath(path)
      const res = await validateWorkspaceDir(path)
      if (!res.ok) {
        setProblem({
          title: "Can't add this folder",
          path: tildify(path, home),
          detail: asSentence(res.error),
        })
        setBusyPath(null)
        return
      }
      try {
        await upsertSavedFolder(res.path)
      } catch (err) {
        setProblem({
          title: "Can't save this folder",
          path: tildify(res.path, home),
          detail: asSentence(errMsg(err)),
        })
        setBusyPath(null)
        return
      }
      setBusyPath(null)
      onOpenChange(false)
      onAdded(res.path)
    },
    [busyPath, home, onAdded, onOpenChange],
  )

  /** Point the field at a folder, ready to list its children. */
  const go = (path: string) => {
    const shown = tildify(path, home)
    setText(shown === '/' ? '/' : `${shown}/`)
    // Stepping into a folder picks it; the listing is for going further.
    setActive(NONE)
    setProblem(null)
    if (pointerFine) inputRef.current?.focus()
  }

  /**
   * Make a folder inside the one being listed (the shell worker's
   * `shell::fs::mkdir`, held to the same workspace roots as the listing),
   * then step into it so "Add folder" points at it.
   */
  const createFolder = async (raw: string) => {
    const name = raw.trim()
    if (!dir || !name || creating) return
    if (name === '.' || name === '..' || /[/\\]/.test(name)) {
      setProblem({
        title: 'Choose another name',
        detail: 'A folder name can’t contain / or be . or ..',
      })
      return
    }
    const path = dir === '/' ? `/${name}` : `${dir}/${name}`
    setProblem(null)
    setCreating(true)
    try {
      const client = await getIiiClient()
      const res = await client.call<{ code?: string; message?: string }>(
        'shell::fs::mkdir',
        { path },
      )
      if (res?.code) throw new Error(res.message ?? res.code)
    } catch (err) {
      setProblem({
        title: "Can't create this folder",
        path: tildify(path, home),
        detail: asSentence(errMsg(err)),
      })
      setCreating(false)
      return
    }
    setCreating(false)
    setNewFolder(null)
    // Re-read the parent so the new folder is listed when you come back up.
    setListings(({ [dir]: _stale, ...rest }) => rest)
    go(path)
  }
  const startNewFolder = (name = '') => {
    if (!pathMode || !dir) return
    setProblem(null)
    setNewFolder(name)
  }

  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing) return
    const atEnd = event.currentTarget.selectionStart === text.length
    if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
      event.preventDefault()
      void add(target)
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      if (!rows.length) return
      if (activeIndex === NONE) {
        setActive(event.key === 'ArrowDown' ? 0 : rows.length - 1)
        return
      }
      const step = event.key === 'ArrowDown' ? 1 : -1
      setActive((activeIndex + step + rows.length) % rows.length)
    } else if (event.key === 'Enter') {
      event.preventDefault()
      // A repository is a destination; any other folder is a way through.
      if (activeRow) {
        if (activeRow.git || activeRow.saved) void add(activeRow.path)
        else go(activeRow.path)
      } else if (pathMode && !segment) void add(dir)
    } else if (
      (event.key === 'Tab' && !event.shiftKey) ||
      (event.key === 'ArrowRight' && atEnd)
    ) {
      const into = ghostFor ?? activeRow ?? rows[0]
      if (!into) return
      event.preventDefault()
      go(into.path)
    } else if (
      event.key === 'Backspace' &&
      pathMode &&
      atEnd &&
      text.endsWith('/') &&
      text.length > 1 &&
      event.currentTarget.selectionEnd === event.currentTarget.selectionStart
    ) {
      // Backspace over a trailing slash climbs a level.
      event.preventDefault()
      go(parentOf(expandHome(text.slice(0, -1), home)))
    }
  }

  const crumbs = dir ? crumbsOf(dir, home) : []
  const onSaved = !pathMode && !segment
  const loading = pathMode ? listing === undefined : onSaved && !savedLoaded
  // The saved folders are the list itself at the top level; browsing keeps
  // the most recent ones a click away.
  const recentChips = pathMode ? recent.slice(0, RECENT_CHIPS) : []

  let note: ReactNode = null
  if (!loading && rows.length === 0) {
    note = listingError ? (
      <FolderNotice
        tone="alert"
        problem={{
          title: "This folder can't be read",
          detail: `${asSentence(listingError)} Go up one level, or choose another folder.`,
        }}
        action={
          dir && dir !== '/' ? (
            <Button
              type="button"
              variant="secondary"
              className="max-sm:h-control-touch"
              onClick={() => go(parentOf(dir))}
            >
              Up one level
            </Button>
          ) : null
        }
      />
    ) : !pathMode && !segment ? (
      <>
        Start with <Mono>~/</Mono> or <Mono>/</Mono> to browse, or type a folder
        name to search.
      </>
    ) : segment && pathMode && dir ? (
      <span className="flex flex-col items-center gap-3">
        <span>No folder matches “{segment}”.</span>
        <Button
          type="button"
          variant="secondary"
          className="max-sm:h-control-touch"
          disabled={creating}
          onClick={() => void createFolder(segment)}
        >
          <FolderPlus aria-hidden />
          Create “{segment}” here
        </Button>
      </span>
    ) : segment ? (
      <>No folder matches “{segment}”.</>
    ) : (
      <>No subfolders here. Add this folder, or go up with ⌫.</>
    )
  }

  let rowNumber = -1
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!busyPath) onOpenChange(next)
      }}
    >
      <PanelDialogContent
        ref={popupRef}
        variant="sheet"
        showCloseButton={!phone}
        className="flex h-[min(38rem,calc(100dvh-2rem))] flex-col overflow-hidden [--dialog-max-width:40rem] max-sm:h-[calc(100dvh-1.5rem)]"
        initialFocus={pointerFine ? inputRef : () => false}
        onKeyDown={(event) => {
          if (bindingMatchesEvent(NEW_FOLDER_BINDING, event)) {
            event.preventDefault()
            startNewFolder()
          }
        }}
      >
        <KeyboardLift popup={popupRef} />
        {phone ? (
          <DialogClose
            render={
              <IconButton
                label="Close"
                size="touch"
                tooltip={false}
                className="absolute top-3 right-1.5"
              />
            }
          >
            <X className="size-5" aria-hidden />
          </DialogClose>
        ) : null}
        <div className="shrink-0 pt-1.5 pr-14 pl-2 sm:pt-5 sm:pl-5">
          <PanelDialogTitle>
            <span className="block max-sm:text-lg max-sm:leading-6 max-sm:font-semibold">
              Add folder
            </span>
          </PanelDialogTitle>
          <PanelDialogDescription className="sr-only">
            Choose the folder a chat works in: a saved folder, or type a path to
            browse.
          </PanelDialogDescription>
        </div>

        {/* The path field: the surface's one control. */}
        <div className="shrink-0 px-2 pt-4 sm:px-5">
          <div className="relative flex h-11 items-center gap-2.5 rounded-md border border-input bg-field px-3.5 transition duration-(--motion-duration-control) focus-within:border-foreground/30 focus-within:ring-3 focus-within:ring-foreground/10">
            {busyPath ? (
              <Loader2
                className="size-4 shrink-0 animate-spin text-muted-foreground"
                aria-hidden
              />
            ) : (
              <Folder className="size-4 shrink-0 text-ink-faint" aria-hidden />
            )}
            <div className="relative min-w-0 flex-1">
              {/* Ghost text: the typed path, invisible, then the completion. */}
              {ghost ? (
                <div
                  aria-hidden
                  className="pointer-events-none absolute inset-0 flex items-center overflow-hidden font-mono text-base whitespace-pre sm:text-sm"
                >
                  <span className="invisible">{text}</span>
                  <span className="text-muted-foreground/60">{ghost}</span>
                </div>
              ) : null}
              <input
                ref={inputRef}
                value={text}
                onChange={(event) => {
                  setText(event.target.value)
                  setActive(highlightFor(event.target.value))
                  setProblem(null)
                }}
                onKeyDown={onKeyDown}
                disabled={busyPath !== null}
                placeholder="~/path/to/folder or a folder name"
                aria-label="Folder path or name"
                role="combobox"
                aria-expanded="true"
                aria-controls="add-project-list"
                aria-autocomplete="both"
                aria-activedescendant={
                  activeIndex >= 0
                    ? `add-project-row-${activeIndex}`
                    : undefined
                }
                name="project-path"
                autoCapitalize="none"
                autoCorrect="off"
                autoComplete="off"
                spellCheck={false}
                className="relative h-10 w-full bg-transparent font-mono text-base text-foreground sm:text-sm placeholder:font-inter placeholder:text-muted-foreground focus:outline-none disabled:opacity-60"
              />
            </div>
            {ghost && pointerFine ? (
              <KeyHint binding="Tab" className="shrink-0" />
            ) : null}
          </div>
        </div>

        {problem ? (
          <div className="shrink-0 px-2 pt-3 sm:px-5">
            <FolderNotice problem={problem} />
          </div>
        ) : null}

        {recentChips.length ? (
          <div className="flex shrink-0 items-center gap-1.5 overflow-x-auto px-2 pt-3 [scrollbar-width:none] sm:px-5 [&::-webkit-scrollbar]:hidden">
            <span className="mr-1 shrink-0 text-body text-ink-faint">
              Recent
            </span>
            {recentChips.map((project) => (
              <Button
                key={project.path}
                type="button"
                variant="secondary"
                size="lg"
                title={tildify(project.path, home)}
                disabled={busyPath !== null}
                onClick={() => void add(project.path)}
                className="max-w-44 max-sm:h-control-touch"
              >
                <History
                  className="size-4 shrink-0 text-muted-foreground"
                  aria-hidden
                />
                <span className="truncate">
                  {project.name || basename(project.path)}
                </span>
              </Button>
            ))}
          </div>
        ) : null}

        {/* Where the listing is: crumbs that jump, and what it holds. */}
        <div className="mt-3 flex min-h-12 shrink-0 items-center gap-2 border-t border-edge px-2 sm:px-5">
          {pathMode ? (
            <nav
              aria-label="Folder"
              className="min-w-0 flex-1 overflow-x-auto whitespace-nowrap [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
            >
              <ol className="-ml-1 flex items-center font-mono">
                {crumbs.map((crumb, i) => {
                  const last = i === crumbs.length - 1
                  return (
                    <li key={crumb.path} className="flex items-center">
                      {i > 0 ? (
                        <ChevronRight
                          className="size-4 shrink-0 text-muted-foreground/50"
                          aria-hidden
                        />
                      ) : null}
                      <Pressable
                        onClick={() => go(crumb.path)}
                        aria-current={last ? 'location' : undefined}
                        className={cn(
                          'inline-flex h-7 items-center rounded-md px-1 text-sm transition-colors duration-(--motion-duration-control) hover:bg-surface-hover max-sm:h-11',
                          last
                            ? 'font-medium text-foreground'
                            : 'text-muted-foreground hover:text-foreground',
                        )}
                      >
                        {crumb.label}
                      </Pressable>
                    </li>
                  )
                })}
              </ol>
            </nav>
          ) : (
            <span className="min-w-0 flex-1 truncate text-sm font-medium text-foreground">
              {segment ? `Folders named “${segment}”` : 'Saved folders'}
            </span>
          )}
          <span className="shrink-0 text-body text-ink-faint tabular-nums max-sm:hidden">
            {pathMode && folderListing
              ? countLabel(folderListing.folders)
              : !pathMode && segment
                ? `${rows.length} found`
                : onSaved && recent.length
                  ? `${recent.length} folder${recent.length === 1 ? '' : 's'}`
                  : null}
          </span>
          {onSaved && home ? (
            <Button
              type="button"
              variant="quiet"
              className="-mr-2 max-sm:h-control-touch"
              disabled={busyPath !== null}
              onClick={() => go(home)}
            >
              <Folder aria-hidden />
              Browse
            </Button>
          ) : null}
          {pathMode && dir ? (
            <Button
              type="button"
              variant="quiet"
              className="-mr-2 max-sm:h-control-touch"
              disabled={busyPath !== null || creating}
              onClick={() => startNewFolder()}
              title={`New folder in ${tildify(dir, home)}`}
            >
              <FolderPlus aria-hidden />
              New folder
              {pointerFine ? <KeyHint binding={NEW_FOLDER_BINDING} /> : null}
            </Button>
          ) : null}
        </div>

        <div
          ref={listRef}
          id="add-project-list"
          role="listbox"
          aria-label="Folders"
          className="min-h-0 flex-1 overflow-y-auto overscroll-contain pb-2 sm:px-3"
        >
          {newFolder !== null && dir ? (
            <form
              className="mb-0.5 flex h-12 items-center gap-3 rounded-md bg-muted px-2 sm:h-11"
              onSubmit={(event) => {
                event.preventDefault()
                void createFolder(newFolder)
              }}
            >
              {creating ? (
                <Loader2
                  className="size-4 shrink-0 animate-spin text-muted-foreground"
                  aria-hidden
                />
              ) : (
                <FolderPlus
                  className="size-4 shrink-0 text-muted-foreground"
                  aria-hidden
                />
              )}
              <input
                autoFocus
                value={newFolder}
                onChange={(event) => setNewFolder(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === 'Escape') {
                    event.preventDefault()
                    event.stopPropagation()
                    setNewFolder(null)
                    if (pointerFine) inputRef.current?.focus()
                  }
                }}
                onBlur={() => {
                  if (!creating && !newFolder.trim()) setNewFolder(null)
                }}
                disabled={creating}
                placeholder="Folder name"
                aria-label={`New folder in ${tildify(dir, home)}`}
                spellCheck={false}
                autoCapitalize="off"
                autoComplete="off"
                className="min-w-0 flex-1 bg-transparent text-base text-foreground outline-none placeholder:text-muted-foreground sm:text-sm"
              />
              {pointerFine ? (
                <span className="shrink-0 text-xs text-muted-foreground">
                  {creating ? 'Creating…' : '↵ create · esc cancel'}
                </span>
              ) : (
                <Button type="submit" disabled={creating || !newFolder.trim()}>
                  {creating ? 'Creating…' : 'Create'}
                </Button>
              )}
            </form>
          ) : null}
          {loading ? (
            <div
              className="space-y-1 p-1"
              role="status"
              aria-label="Reading folder"
            >
              {/* Each placeholder row a step fainter than the one above. */}
              {['opacity-100', 'opacity-80', 'opacity-60', 'opacity-40'].map(
                (fade) => (
                  <div
                    key={fade}
                    className={cn(
                      'h-11 animate-pulse rounded-md bg-muted/60 motion-reduce:animate-none',
                      fade,
                    )}
                  />
                ),
              )}
            </div>
          ) : note ? (
            <div className="flex h-full min-h-32 items-center justify-center px-3 text-center text-sm text-muted-foreground">
              <span>{note}</span>
            </div>
          ) : (
            sections.map((section) => (
              // biome-ignore lint/a11y/useSemanticElements: a listbox groups its options with role=group; a fieldset is a form control group
              <div
                key={section.id}
                role="group"
                aria-label={section.label ?? undefined}
                className="pb-1 last:pb-0"
              >
                {section.label ? (
                  <div className="px-2 pt-2 pb-1 text-body text-ink-faint">
                    {section.label}
                  </div>
                ) : null}
                {section.rows.map((row) => {
                  rowNumber += 1
                  const i = rowNumber
                  return (
                    <FolderRow
                      key={`${section.id}:${row.path}`}
                      id={`add-project-row-${i}`}
                      row={row}
                      home={home}
                      active={i === activeIndex}
                      busy={busyPath === row.path}
                      disabled={busyPath !== null}
                      onOpen={() =>
                        row.saved ? void add(row.path) : go(row.path)
                      }
                      onAdd={() => void add(row.path)}
                    />
                  )
                })}
              </div>
            ))
          )}
        </div>

        {/* The decision: exactly which folder, then Cancel / Add. */}
        <footer className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-2 border-t border-edge px-2 pt-3 sm:px-5 sm:pb-3">
          <span className="min-w-0 flex-1 truncate text-sm text-ink-faint max-sm:basis-full">
            {target ? (
              <span className="font-mono text-body">
                {tildify(target, home)}
              </span>
            ) : (
              'Pick a folder to add'
            )}
          </span>
          <Button
            type="button"
            variant="secondary"
            size="lg"
            className="max-sm:hidden"
            disabled={busyPath !== null}
            onClick={() => onOpenChange(false)}
          >
            Cancel
          </Button>
          <Button
            type="button"
            size="lg"
            className="max-sm:h-12 max-sm:flex-1"
            disabled={!target || busyPath !== null}
            onClick={() => void add(target)}
          >
            {busyPath ? 'Adding…' : 'Add folder'}
            {pointerFine ? (
              // The caps trail the label; the button tightens its end for them.
              <span data-icon="inline-end" className="ml-1 flex">
                <KeyHint binding="Mod+Enter" tone="on-primary" />
              </span>
            ) : null}
          </Button>
        </footer>
      </PanelDialogContent>
    </Dialog>
  )
}

function FolderRow({
  id,
  row,
  home,
  active,
  busy,
  disabled,
  onOpen,
  onAdd,
}: {
  id: string
  row: Row
  home: string | null
  active: boolean
  busy: boolean
  disabled: boolean
  onOpen: () => void
  onAdd: () => void
}) {
  const RowIcon = row.git ? FolderGit2 : Folder
  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the path field owns the keys (aria-activedescendant); the row only takes the pointer
    <div
      id={id}
      role="option"
      tabIndex={-1}
      aria-selected={active}
      data-active={active}
      title={row.path}
      onClick={onOpen}
      className={cn(
        // Hover is only a wash: it never moves the selection, so passing
        // over a subfolder on the way to "Add folder" can't change what
        // it adds. The arrows and the search move the selection.
        'group/row flex min-h-12 w-full cursor-pointer scroll-my-1 items-center gap-3 rounded-md px-2 transition-colors duration-(--motion-duration-control) hover:bg-surface-hover sm:min-h-11',
        active && 'bg-surface-hover',
      )}
    >
      {busy ? (
        <Loader2
          className="size-4 shrink-0 animate-spin text-muted-foreground"
          aria-hidden
        />
      ) : (
        <RowIcon
          className="size-5 shrink-0 text-ink-faint sm:size-4.5"
          aria-hidden
        />
      )}
      <span className="flex min-w-0 flex-1 items-baseline gap-2">
        <span className="max-w-[65%] shrink-0 truncate text-base text-foreground sm:text-sm">
          <Highlighted text={row.name} ranges={row.ranges} />
        </span>
        {row.showWhere ? (
          <span className="min-w-0 truncate text-body text-ink-faint">
            {tildify(parentOf(row.path), home)}
          </span>
        ) : null}
      </span>
      {/* Add shows on the highlighted row; a click elsewhere on the row
 opens the folder instead. */}
      <span
        className={cn(
          'flex shrink-0 transition-opacity duration-(--motion-duration-control)',
          active
            ? 'opacity-100'
            : 'opacity-0 group-hover/row:opacity-100 pointer-coarse:opacity-100',
        )}
      >
        <Button
          type="button"
          variant="secondary"
          size="sm"
          tabIndex={-1}
          disabled={disabled}
          onClick={(event) => {
            event.stopPropagation()
            onAdd()
          }}
        >
          Add
        </Button>
      </span>
      <ChevronRight
        className="size-4 shrink-0 text-muted-foreground/60"
        aria-hidden
      />
    </div>
  )
}

function Highlighted({
  text,
  ranges,
}: {
  text: string
  ranges?: Array<[number, number]>
}) {
  if (!ranges?.length) return <>{text}</>
  const parts: ReactNode[] = []
  let at = 0
  for (const [start, end] of ranges) {
    if (start > at) parts.push(text.slice(at, start))
    parts.push(
      <mark
        key={start}
        className="bg-transparent font-semibold text-foreground"
      >
        {text.slice(start, end)}
      </mark>,
    )
    at = end
  }
  if (at < text.length) parts.push(text.slice(at))
  return <>{parts}</>
}

function Mono({ children }: { children: ReactNode }) {
  return <span className="font-mono text-foreground">{children}</span>
}

/** `~ › conductor › repos` as jump targets, home collapsed to `~`. */
function crumbsOf(
  dir: string,
  home: string | null,
): Array<{ path: string; label: string }> {
  const out: Array<{ path: string; label: string }> = []
  let base = '/'
  let rest = dir
  if (home && (dir === home || dir.startsWith(`${home}/`))) {
    out.push({ path: home, label: '~' })
    base = home
    rest = dir.slice(home.length)
  } else {
    out.push({ path: '/', label: '/' })
  }
  for (const part of rest.split('/').filter(Boolean)) {
    base = base === '/' ? `/${part}` : `${base}/${part}`
    out.push({ path: base, label: part })
  }
  return out
}

function countLabel(folders: IndexedFolder[]): string {
  const visible = folders.filter((f) => !f.name.startsWith('.'))
  const repos = visible.filter((f) => f.git).length
  const n = visible.length
  const base = `${n} folder${n === 1 ? '' : 's'}`
  return repos ? `${base} · ${repos} repo${repos === 1 ? '' : 's'}` : base
}
