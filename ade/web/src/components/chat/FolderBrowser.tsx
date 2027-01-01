import {
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  CornerDownLeft,
  HardDrive,
} from '@iii-workers/icons'
import { type KeyboardEvent, useEffect, useRef, useState } from 'react'
import { FolderGlyph } from '@/components/projects/ProjectDot'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import { MiddleTruncatePath } from '@/components/ui/MiddleTruncatePath'
import { Pressable } from '@/components/ui/Pressable'
import { SearchField } from '@/components/ui/SearchField'
import { tildePath } from '@/lib/backend/projects'
import { getIiiClient } from '@/lib/iii-client'
import { cn } from '@/lib/utils'
import {
  errMsg,
  WORKSPACE_LIST_FUNCTION_ID,
  WORKSPACE_ROOTS_FUNCTION_ID,
} from '@/lib/working-dir'
import { asSentence, FolderNotice, type FolderProblem } from './FolderNotice'

/**
 * Folder browsing for "Add folder" in the picker's sheet: one folder at a
 * time, one shell workspace listing per level, and the button that uses it
 * always in reach at the foot. (With a pointer, Add folder is
 * `OpenFolderPicker`.)
 *
 * A tap opens a folder. The search box also drives it from a keyboard: ↑/↓
 * move, ↵ or → open, ← goes up, Cmd/Ctrl+↵ uses the highlighted folder (or
 * the current one when nothing is highlighted). Typing filters the current
 * folder and highlights the first match; an absolute path jumps there on ↵
 * or is used on Cmd/Ctrl+↵.
 */

interface DirEntry {
  name: string
  path: string
}

interface Listing {
  dirs: DirEntry[]
  error?: string
}

export function basename(p: string): string {
  const parts = p.split('/').filter(Boolean)
  return parts.length ? parts[parts.length - 1] : p
}

export function parentOf(p: string): string {
  const trimmed = p.replace(/\/+$/, '')
  const idx = trimmed.lastIndexOf('/')
  return idx <= 0 ? '/' : trimmed.slice(0, idx)
}

export const isAbsPath = (s: string) => s.trim().startsWith('/')

function within(p: string, root: string): boolean {
  return p === root || p.startsWith(root === '/' ? '/' : `${root}/`)
}

/** `path` and up to `depth - 1` of its ancestors, never above `root`. */
export function trailOf(path: string, root: string, depth: number): string[] {
  const trail = [path]
  while (trail.length < depth && trail[0] !== root) {
    const up = parentOf(trail[0])
    if (up === trail[0] || !within(up, root)) break
    trail.unshift(up)
  }
  return trail
}

async function listDirs(dir: string): Promise<DirEntry[]> {
  const client = await getIiiClient()
  const res = await client.call<{
    entries?: Array<DirEntry & { kind: string }>
  }>(WORKSPACE_LIST_FUNCTION_ID, { path: dir, page_size: 200 })
  return (res?.entries ?? [])
    .filter((e) => e.kind === 'dir')
    .map(({ name, path }) => ({ name, path }))
    .sort((a, b) => a.name.localeCompare(b.name))
}

export function FolderBrowser({
  busy,
  problem,
  onUse,
  onBack,
}: {
  /** The picker is validating a folder. */
  busy: boolean
  /** Why the picker refused the last folder. */
  problem: FolderProblem | null
  onUse: (dir: string) => void
  /** Back to the folder list, when the sheet's own header doesn't offer it. */
  onBack?: () => void
}) {
  const [roots, setRoots] = useState<string[] | null>(null)
  const [rootsError, setRootsError] = useState<string | null>(null)
  const [root, setRoot] = useState<string | null>(null)
  // null = the roots list (only when there are several roots)
  const [path, setPath] = useState<string | null>(null)
  // ponytail: listings live as long as the browser does (one dialog open);
  // reopen it to see folders created meanwhile.
  const [listings, setListings] = useState<Record<string, Listing>>({})
  const requested = useRef(new Set<string>())
  const [query, setQuery] = useState('')
  const [activePath, setActivePath] = useState<string | null>(null)
  const inputRef = useRef<HTMLInputElement>(null)
  const bodyRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    let live = true
    void (async () => {
      try {
        const client = await getIiiClient()
        const info = await client.call<{ roots?: string[] }>(
          WORKSPACE_ROOTS_FUNCTION_ID,
          {},
        )
        if (!live) return
        const found = info?.roots ?? []
        setRoots(found)
        if (found.length === 1) {
          setRoot(found[0])
          setPath(found[0])
        }
      } catch (err) {
        if (!live) return
        setRootsError(errMsg(err))
        setRoots([])
      }
    })()
    return () => {
      live = false
    }
  }, [])

  useEffect(() => {
    if (!path || requested.current.has(path)) return
    requested.current.add(path)
    listDirs(path).then(
      (dirs) => setListings((current) => ({ ...current, [path]: { dirs } })),
      (err) =>
        setListings((current) => ({
          ...current,
          [path]: { dirs: [], error: errMsg(err) },
        })),
    )
  }, [path])

  const q = query.trim().toLowerCase()
  const filtering = q !== '' && !isAbsPath(query)
  const current = path ? listings[path] : undefined
  const rows: DirEntry[] = (
    path === null
      ? (roots ?? []).map((r) => ({ name: r, path: r }))
      : (current?.dirs ?? [])
  ).filter((e) => !filtering || e.name.toLowerCase().includes(q))
  const found = rows.findIndex((e) => e.path === activePath)
  // Typing highlights the first match until an arrow key picks another.
  const activeIndex = found === -1 && filtering && rows.length ? 0 : found
  const target = rows[activeIndex]?.path ?? path
  const unreadable = current?.error !== undefined
  const canGoUp = path !== null && (path !== root || (roots?.length ?? 0) > 1)

  // Keep the highlighted row in view.
  // biome-ignore lint/correctness/useExhaustiveDependencies: re-run when rows move under the anchors
  useEffect(() => {
    bodyRef.current
      ?.querySelector('[data-anchor]')
      ?.scrollIntoView({ block: 'nearest' })
  }, [activePath, path, listings])

  const enter = (dir: string, highlight: string | null = null) => {
    if (path === null) setRoot(dir)
    setPath(dir)
    setQuery('')
    setActivePath(highlight)
  }

  const goUp = () => {
    if (!path || !root) return
    if (path !== root) enter(parentOf(path), path)
    else if ((roots?.length ?? 0) > 1) {
      setPath(null)
      setRoot(null)
      setQuery('')
      setActivePath(root)
    }
  }

  const jumpTo = (raw: string) => {
    const p = raw.trim().replace(/\/+$/, '') || '/'
    const matched = [...(roots ?? [])]
      .sort((a, b) => b.length - a.length)
      .find((r) => within(p, r))
    setRoot(matched ?? p)
    setPath(p)
    setQuery('')
    setActivePath(null)
  }

  const use = (dir: string | null) => {
    if (!dir || busy || (unreadable && dir === path)) return
    onUse(dir.trim())
  }

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.nativeEvent.isComposing) return
    if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
      e.preventDefault()
      use(isAbsPath(query) ? query : target)
      return
    }
    // Everything else belongs to the search box; a focused button keeps its own keys.
    if (e.target !== inputRef.current) return
    const hot = rows[activeIndex]
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault()
      if (!rows.length) return
      const step = e.key === 'ArrowDown' ? 1 : -1
      const next =
        activeIndex === -1
          ? step > 0
            ? 0
            : rows.length - 1
          : (activeIndex + step + rows.length) % rows.length
      setActivePath(rows[next].path)
    } else if (e.key === 'Enter') {
      e.preventDefault()
      if (isAbsPath(query)) jumpTo(query)
      else if (hot) enter(hot.path)
    } else if (e.key === 'ArrowRight' && query === '' && hot) {
      e.preventDefault()
      enter(hot.path)
    } else if (e.key === 'ArrowLeft' && query === '') {
      e.preventDefault()
      goUp()
    }
  }

  const crumbs = path && root ? trailOf(path, root, 3) : []
  const refused =
    problem ??
    (rootsError
      ? { title: "Can't list folders", detail: asSentence(rootsError) }
      : null)

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: key routing for the search box and Cmd/Ctrl+Enter anywhere inside
    <div
      className="flex min-h-0 min-w-0 flex-1 flex-col font-inter"
      onKeyDown={onKeyDown}
    >
      <div className="flex shrink-0 items-center px-4 pb-1">
        {onBack ? (
          <IconButton
            label="Back to folders"
            tooltip={false}
            size="touch"
            onClick={onBack}
            className="-ml-3"
          >
            <ChevronLeft className="size-5.5" aria-hidden />
          </IconButton>
        ) : null}
        <SearchField
          ref={inputRef}
          value={query}
          onChange={(next) => {
            setQuery(next)
            setActivePath(null)
          }}
          placeholder={
            path
              ? `Filter ${basename(path)} or paste a path…`
              : 'Filter roots or paste a path…'
          }
          aria-label="Filter folders or paste a path"
          name="folder-search"
          autoCapitalize="none"
          autoCorrect="off"
          autoComplete="off"
          spellCheck={false}
          enterKeyHint="go"
          className="flex-1"
        />
      </div>

      {/* Where you are: one level up, then the path as crumbs. */}
      <div className="flex min-h-11 min-w-0 shrink-0 items-center px-4">
        {canGoUp ? (
          <IconButton
            label="Up one level"
            tooltip={false}
            size="touch"
            onClick={goUp}
            className="-ml-3"
          >
            <ChevronUp className="size-5" aria-hidden />
          </IconButton>
        ) : null}
        {crumbs.length > 0 ? (
          <nav
            aria-label="Breadcrumb"
            className="min-w-0 flex-1 overflow-x-auto whitespace-nowrap [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
          >
            <ol className="flex items-center font-mono text-sm">
              {crumbs.map((p, index, all) => {
                const last = index === all.length - 1
                const label = p === root ? tildePath(p) : basename(p)
                return (
                  <li key={p} className="flex min-w-0 items-center">
                    {index > 0 ? (
                      <span aria-hidden className="px-0.5 text-ink-ghost">
                        /
                      </span>
                    ) : null}
                    {last ? (
                      <span
                        aria-current="page"
                        className="max-w-80 truncate px-1 font-medium text-ink"
                      >
                        {label}
                      </span>
                    ) : (
                      <Pressable
                        onClick={() => enter(p)}
                        className="h-11 min-w-8 max-w-56 truncate rounded-md px-1 text-ink-faint hover:text-ink"
                      >
                        {label}
                      </Pressable>
                    )}
                  </li>
                )
              })}
            </ol>
          </nav>
        ) : (
          <span className="text-sm text-ink-faint">Workspace roots</span>
        )}
      </div>

      {refused ? (
        <div className="shrink-0 px-4 pb-2">
          <FolderNotice problem={refused} />
        </div>
      ) : null}

      <div
        ref={bodyRef}
        className="min-h-0 min-w-0 flex-1 overflow-y-auto overscroll-contain px-2 pb-2"
      >
        {isAbsPath(query) ? (
          <Pressable
            onClick={() => jumpTo(query)}
            className={cn(ROW, 'bg-surface-selected')}
          >
            <CornerDownLeft
              className="size-5 shrink-0 text-ink-faint"
              aria-hidden
            />
            <span className="min-w-0 truncate">
              Go to <span className="font-mono text-sm">{query.trim()}</span>
            </span>
          </Pressable>
        ) : null}

        {roots === null || (path !== null && !current) ? (
          <p role="status" className={NOTE}>
            Loading folders…
          </p>
        ) : unreadable ? (
          <div className="px-2 pt-1">
            <FolderNotice
              tone="alert"
              problem={{
                title: "This folder can't be read",
                detail: `${asSentence(current?.error ?? '')} ${
                  canGoUp
                    ? 'Go up one level, or choose another folder.'
                    : 'Choose another folder.'
                }`,
              }}
              action={
                canGoUp ? (
                  <Button variant="secondary" size="touch" onClick={goUp}>
                    Up one level
                  </Button>
                ) : null
              }
            />
          </div>
        ) : rows.length > 0 ? (
          rows.map((e, index) => (
            <Pressable
              key={e.path}
              data-anchor={index === activeIndex ? '' : undefined}
              onClick={() => enter(e.path)}
              title={e.path}
              className={cn(
                ROW,
                index === activeIndex
                  ? 'bg-surface-hover'
                  : 'hover:bg-surface-hover',
              )}
            >
              {path === null ? (
                <HardDrive
                  className="size-5 shrink-0 text-ink-faint"
                  aria-hidden
                />
              ) : (
                <FolderGlyph className="size-5" />
              )}
              {path === null ? (
                <MiddleTruncatePath
                  path={tildePath(e.name)}
                  title={e.path}
                  className="min-w-0 flex-1"
                />
              ) : (
                <span className="min-w-0 flex-1 truncate">{e.name}</span>
              )}
              <ChevronRight
                className="size-4 shrink-0 text-ink-ghost"
                aria-hidden
              />
            </Pressable>
          ))
        ) : isAbsPath(query) ? null : (
          <p className={NOTE}>
            {filtering
              ? 'No matching folders.'
              : 'No subfolders. You can use this folder.'}
          </p>
        )}
      </div>

      <div className="flex shrink-0 border-t border-edge px-4 pt-3">
        <Button
          size="touch"
          disabled={busy || !target || unreadable}
          onClick={() => use(target)}
          title={target ?? undefined}
          className="min-w-0 flex-1"
        >
          <span className="truncate">
            {target ? `Use ${basename(target)}` : 'Use folder'}
          </span>
        </Button>
      </div>
    </div>
  )
}

const ROW =
  'flex min-h-12.5 w-full min-w-0 items-center gap-3 rounded-md px-2 py-1 text-left text-base text-ink transition-colors duration-[var(--motion-duration-control)]'
const NOTE = 'px-2 py-8 text-center text-sm text-ink-faint'
