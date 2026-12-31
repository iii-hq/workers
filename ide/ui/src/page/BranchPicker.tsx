/* The composer's branch chip and its picker, beside the folder chip in the
   project strip, laid out like the folder picker: a heading, a search field,
   the rows, nothing else. Worktrees come first (a click switches the chat
   into that folder), then branches without one (a click makes one,
   worktrunk's `wt switch`), then a name no branch has offers a worktree for
   a new branch (`wt switch -c`). Hovering a row shows its Merge and Delete.

   It opens at once: the list is read when the chip mounts, kept per
   repository, and only re-read in the background when the picker opens. The
   read leaves out what this list never shows (remote branches, tags, a
   `git status` per worktree). The IDE's header keeps the full menu
   (`WorktreeMenu`). */

import type { ComposerControlProps, FolderActionProps, Host, LiveAnnouncement } from '@iii-dev/console-ui'
import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  Input,
  LiveRegion,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  uiClasses,
} from '@iii-dev/console-ui'
import {
  AlertCircle,
  Check,
  ChevronDown,
  FolderGit2,
  GitBranch,
  GitMerge,
  Loader2,
  Plus,
  Search,
  Trash2,
} from '@iii-workers/icons'
import { type KeyboardEvent, type ReactNode, useEffect, useMemo, useRef, useState } from 'react'
import { splitBranch } from './BranchName'
import { workspaceValidate } from './coder'
import { basename } from './paths'
import { RepoSetup } from './RepoSetup'
import { useWorktreeOps, type WorktreesPage } from './use-worktree-ops'
import {
  CheckoutQuestionDialog,
  DeleteBranchDialog,
  type MergeDraft,
  MergeForm,
  mergeable,
  RemoveWorktreeDialog,
  WARNING,
} from './WorktreeForms'
import { useHeadProbe } from './worktree-head'
import { type Branch, branchOf, type Worktree, type WorktreeList, worktreeAt, worktreePathFor } from './worktrees'

const FINE_POINTER = typeof window !== 'undefined' && window.matchMedia?.('(pointer: fine)').matches

/** Branches without a worktree listed before a filter: the most recently committed. */
const BRANCH_ROWS = 30

/** The chat as the page the worktree operations move: its folder is the
    page's root, and moving the page asks the chat to take a folder the
    worker validated, as the folder picker does. */
function useChatPage(host: Host, sessionId: string, dir: string | null, streaming: boolean, locked: boolean) {
  const live = useRef({ sessionId, dir, streaming, locked, mounted: false })
  live.current.sessionId = sessionId
  live.current.dir = dir
  live.current.streaming = streaming
  live.current.locked = locked
  useEffect(() => {
    live.current.mounted = true
    return () => {
      live.current.mounted = false
    }
  }, [])
  return useMemo<WorktreesPage>(() => {
    const request = (path: string): boolean =>
      live.current.mounted &&
      // The folder stays put while the composer is locked (a turn runs, the
      // harness is away), even for an operation that started before.
      !live.current.locked &&
      (host.chat?.requestWorkingDirectoryChange?.({ sessionId: live.current.sessionId, path }) ?? false)
    return {
      mounted: () => live.current.mounted,
      root: () => live.current.dir,
      chatDir: () => live.current.dir,
      sessionId: () => live.current.sessionId,
      unsaved: () => [],
      turnActive: () => live.current.streaming,
      changed: () => {},
      moveIde: async (path) => {
        const valid = await workspaceValidate(host, path).then(
          (result) => result.path,
          () => null,
        )
        const moved = valid !== null && request(valid)
        return { moved, chatDir: moved ? valid : live.current.dir }
      },
      moveChat: request,
    }
  }, [host])
}

/** A row: a branch with its worktree, if it has one, or a worktree no
    branch names (detached, bare). */
interface Entry {
  name: string
  branch: Branch | null
  wt: Worktree | null
}

/** Worktrees first (the default branch's leading), then branches without
    one, the most recently committed first. */
function entriesOf(list: WorktreeList): { worktrees: Entry[]; branches: Entry[] } {
  // Git can check one branch out twice (`worktree add --force`): the first
  // worktree, the main one if it is among them, gets the branch's row.
  const byBranch = new Map<string | null, Worktree>()
  for (const wt of list.worktrees) if (!byBranch.has(branchOf(wt))) byBranch.set(branchOf(wt), wt)
  const worktrees: Entry[] = []
  const branches: Entry[] = []
  for (const branch of list.branches) {
    const wt = byBranch.get(branch.name) ?? null
    ;(wt ? worktrees : branches).push({ name: branch.name, branch, wt })
  }
  const listed = new Set(list.branches.map((branch) => branch.name))
  for (const wt of list.worktrees) {
    const own = branchOf(wt)
    if (own === null || !listed.has(own) || byBranch.get(own) !== wt)
      worktrees.push({ name: own ?? '', branch: null, wt })
  }
  const first = worktrees.findIndex((entry) => entry.name === list.defaultBranch)
  if (first > 0) worktrees.unshift(...worktrees.splice(first, 1))
  return { worktrees, branches }
}

const removable = (wt: Worktree) => !wt.main && !wt.bare

/** What Enter or a click on a row does. */
type Item = { kind: 'entry'; key: string; entry: Entry } | { kind: 'create'; key: string; name: string }

/** The console has a place for what belongs to the folder: its menu, and the
    Context pane. One without keeps the chip beside the folder. */
const takesFolderActions = (host: Host) => host.chat?.registerFolderAction !== undefined

/** "Create repository", for a folder that has none. */
export function createRepositoryAction(host: Host) {
  return function RepositoryAction({ workingDir, disabled }: FolderActionProps) {
    // Undefined while it is read: nothing appears that would go again.
    return useHeadProbe(host, workingDir, '') === null ? (
      <CreateRepository host={host} dir={workingDir} frozen={!!disabled} className="shui-bp-menu-row" />
    ) : null
  }
}

export function createBranchPicker(host: Host) {
  return function BranchPickerControl({ sessionId, isStreaming, workingDir, locked }: ComposerControlProps) {
    const dir = workingDir ?? null
    // Like the folder beside it: no moving the chat while the composer is locked.
    const frozen = locked ?? isStreaming
    const page = useChatPage(host, sessionId, dir, isStreaming, frozen)
    return <BranchPicker host={host} dir={dir} page={page} frozen={frozen} rereadKey={String(isStreaming)} />
  }
}

function BranchPicker({
  host,
  dir,
  page,
  frozen,
  rereadKey,
}: {
  host: Host
  dir: string | null
  page: WorktreesPage
  frozen: boolean
  rereadKey: string
}) {
  const [open, setOpen] = useState(false)
  // Undefined until the folder's first read lands (a folder seen before
  // answers at once); null in no repository.
  const head = useHeadProbe(host, dir, rereadKey)
  const hidden = dir === null || head == null
  // Read while the chip shows, not only while the picker is open: opening
  // paints the list it already has. No per-worktree status, no remote refs.
  const ops = useWorktreeOps(host, dir, page, !hidden, 'menu', false, false)
  const [query, setQuery] = useState('')
  const [active, setActive] = useState(0)
  const [merging, setMerging] = useState<MergeDraft | null>(null)
  const [unseen, setUnseen] = useState(false)
  const [announcement, setAnnouncement] = useState<LiveAnnouncement | null>(null)
  // The Create branch dialog: the name being typed, null while closed.
  const [naming, setNaming] = useState<string | null>(null)
  const inputRef = useRef<HTMLInputElement>(null)
  const listRef = useRef<HTMLDivElement>(null)
  const chipRef = useRef<HTMLButtonElement>(null)
  const openRef = useRef(open)
  openRef.current = open
  const noteSeqRef = useRef(ops.noteSeq)
  const cancelRemove = useRef(ops.cancelRemove)
  cancelRemove.current = () => {
    ops.cancelRemove()
    ops.cancelDeleteBranch()
  }
  const { list, busy } = ops
  const groups = useMemo(() => (list === null ? null : entriesOf(list)), [list])

  // A checkout that stopped to ask: its dialog takes over from the picker.
  useEffect(() => {
    if (ops.checkoutQuestion !== null) setOpen(false)
  }, [ops.checkoutQuestion])
  useEffect(() => {
    if (frozen) setOpen(false)
  }, [frozen])
  // The chat left the repository: the picker and a removal waiting for
  // confirmation go, rather than pop back up when the chip returns.
  useEffect(() => {
    if (!hidden) return
    setOpen(false)
    cancelRemove.current()
  }, [hidden])
  // Every outcome of an operation started here is announced; one that lands
  // while the picker is closed marks the chip until it opens.
  useEffect(() => {
    if (ops.noteSeq === noteSeqRef.current) return
    noteSeqRef.current = ops.noteSeq
    const text = ops.note
    if (text === null || !ops.noteIsMine) return
    setAnnouncement((previous) => ({
      seq: (previous?.seq ?? 0) + 1,
      text,
      urgency: WARNING.test(text) ? 'assertive' : 'polite',
    }))
    if (!openRef.current) setUnseen(true)
  }, [ops.noteSeq, ops.note, ops.noteIsMine])
  // The highlighted row stays in view as the arrows move it.
  useEffect(() => {
    if (!open) return
    listRef.current?.querySelector('[data-active]')?.scrollIntoView({ block: 'nearest' })
  }, [active, open])

  if (dir === null) return null
  // Still reading: the chip's place, quietly, so it never pops in.
  if (head === undefined) {
    return (
      <span className="shui-bp-root" aria-hidden>
        <span className="shui-bp-chip" data-loading="">
          <GitBranch className="shui-bp-chip-icon" />
          <span className={`shui-bp-chip-skeleton ${uiClasses.pulse}`} />
        </span>
      </span>
    )
  }
  if (head === null) {
    return takesFolderActions(host) ? null : (
      <CreateRepository host={host} dir={dir} frozen={frozen} className="shui-bp-chip" />
    )
  }

  const note = ops.note
  const target = list?.defaultBranch ?? null
  const here = list === null ? null : worktreeAt(list.worktrees, dir)
  // The branch this chat's folder is on: what Create branch starts from.
  const currentBranch = here !== null ? branchOf(here) : head.branch
  const mainPath = list?.worktrees[0]?.path ?? ''
  const needle = query.trim()
  const lowered = needle.toLowerCase()
  // A folder named `<repo>.<branch>` only repeats the branch: it is not shown.
  const conventional = (wt: Worktree) => {
    const own = branchOf(wt)
    return !wt.main && own !== null && wt.path === worktreePathFor(mainPath, own)
  }
  const folderOf = (wt: Worktree) => (conventional(wt) ? null : basename(wt.path))
  const matchOf = (entry: Entry) =>
    lowered === '' ||
    entry.name.toLowerCase().includes(lowered) ||
    (entry.wt !== null && !entry.wt.main && (folderOf(entry.wt)?.toLowerCase().includes(lowered) ?? false))
  // Unfiltered, the current worktree leads; filtered, the name typed does,
  // past any cap.
  const rank = (entry: Entry) =>
    needle === '' ? Number(entry.wt !== null && entry.wt.path === here?.path) : Number(entry.name === needle)
  const ordered = (entries: Entry[]) => [...entries].sort((a, b) => rank(b) - rank(a))
  const worktreeRows = groups === null ? [] : ordered(groups.worktrees.filter(matchOf))
  const branchMatches = groups === null ? [] : ordered(groups.branches.filter(matchOf))
  const branchRows = branchMatches.slice(0, BRANCH_ROWS)
  const moreBranches = branchMatches.length - branchRows.length
  const creatable =
    groups !== null &&
    needle !== '' &&
    !groups.worktrees.some((entry) => entry.name === needle) &&
    !groups.branches.some((entry) => entry.name === needle)
  const items: Item[] = [
    ...worktreeRows.map((entry): Item => ({ kind: 'entry', key: entry.wt?.path ?? entry.name, entry })),
    ...branchRows.map((entry): Item => ({ kind: 'entry', key: `branch:${entry.name}`, entry })),
    ...(creatable ? [{ kind: 'create', key: 'create', name: needle } as Item] : []),
  ]
  const usable = (item: Item) =>
    item.kind === 'create' ||
    item.entry.wt === null ||
    (!item.entry.wt.prunable && !item.entry.wt.bare && item.entry.wt.path !== here?.path)
  const activeIndex = Math.min(active, Math.max(items.length - 1, 0))
  const unseenWarning = unseen && note !== null && WARNING.test(note)

  const onOpenChange = (next: boolean) => {
    setOpen(next)
    if (!next) return
    setQuery('')
    setMerging(null)
    setUnseen(false)
    // The first row after the current one: what a switch most likely wants.
    setActive(0)
    // What it shows is the last read; this one catches anything since.
    ops.reload()
  }
  const focusChip = () => requestAnimationFrame(() => chipRef.current?.focus())
  // Created means moved in: the picker closes as a switch does; a failure
  // keeps it open with its note.
  const createFor = (branch: string) =>
    ops.create(branch, () => {
      setQuery('')
      setOpen(false)
    })
  const run = (item: Item | undefined) => {
    if (item === undefined || busy) return
    if (item.kind === 'create') return createFor(item.name)
    const { wt } = item.entry
    if (wt === null) return createFor(item.entry.name)
    if (wt.prunable || wt.bare) return
    if (wt.path !== here?.path) ops.switchTo(wt)
    setOpen(false)
  }
  const move = (by: number) => {
    if (items.length === 0) return
    setActive((activeIndex + by + items.length) % items.length)
  }
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      move(event.key === 'ArrowDown' ? 1 : -1)
    } else if (event.key === 'Home' && needle === '') {
      event.preventDefault()
      setActive(0)
    } else if (event.key === 'End' && needle === '') {
      event.preventDefault()
      setActive(items.length - 1)
    } else if (
      event.key === 'Enter' &&
      // Safari commits a composition with an Enter that is no longer composing.
      !event.nativeEvent.isComposing &&
      event.nativeEvent.keyCode !== 229
    ) {
      event.preventDefault()
      const item = items[activeIndex]
      if (item && usable(item)) run(item)
    }
  }
  const openMerge = (key: string, read: () => Promise<string>) => {
    setMerging({ path: key, squash: true, message: '' })
    void read().then((message) =>
      setMerging((draft) => (draft?.path === key && draft.message === '' ? { ...draft, message } : draft)),
    )
  }

  const rowActions = (entry: Entry): ReactNode => {
    const { wt } = entry
    const own = target !== null && entry.name !== target
    const merge =
      wt === null
        ? own
          ? () => openMerge(`branch:${entry.name}`, () => ops.branchMergeMessage(entry.name))
          : null
        : mergeable(wt, target)
          ? () => openMerge(wt.path, () => ops.mergeMessage(wt))
          : null
    const remove =
      wt === null
        ? own
          ? { label: `Delete branch ${entry.name}`, run: () => ops.askDeleteBranch(entry.name) }
          : null
        : removable(wt) && wt.path !== here?.path
          ? {
              label: `${wt.prunable ? 'Prune' : 'Remove'} worktree ${basename(wt.path)}`,
              run: () => ops.askRemove(wt),
            }
          : null
    if (merge === null && remove === null) return null
    return (
      <span className="shui-bp-actions">
        {merge ? (
          <button
            type="button"
            tabIndex={-1}
            className="shui-bp-action"
            aria-label={`Merge ${entry.name} into ${target}`}
            aria-disabled={busy || undefined}
            onClick={(event) => {
              event.stopPropagation()
              if (!busy) merge()
            }}
          >
            <GitMerge aria-hidden />
          </button>
        ) : null}
        {remove ? (
          <button
            type="button"
            tabIndex={-1}
            className="shui-bp-action"
            data-tone="alert"
            aria-label={remove.label}
            aria-disabled={busy || undefined}
            onClick={(event) => {
              event.stopPropagation()
              if (busy) return
              // The confirmation is a dialog of its own: the picker gives way.
              setOpen(false)
              remove.run()
            }}
          >
            <Trash2 aria-hidden />
          </button>
        ) : null}
      </span>
    )
  }

  const row = (item: Item, index: number) => {
    const isActive = index === activeIndex
    const id = `shui-bp-${item.key}`
    const point = () => !isActive && setActive(index)
    if (item.kind === 'create') {
      return (
        // biome-ignore lint/a11y/useKeyWithClickEvents: the search field drives the rows from the keyboard
        <div
          key={item.key}
          id={id}
          role="option"
          tabIndex={-1}
          aria-selected={isActive}
          data-active={isActive || undefined}
          className="shui-bp-row"
          onPointerMove={point}
          onClick={() => run(item)}
        >
          <Plus aria-hidden className="shui-bp-icon" />
          <span className="shui-bp-label">
            Create <strong className="shui-bp-strong">{item.name}</strong>
          </span>
          <span className="shui-bp-meta">from {target ?? 'HEAD'}</span>
        </div>
      )
    }
    const { entry } = item
    const { wt } = entry
    const current = wt !== null && wt.path === here?.path
    const name = entry.name === '' ? (wt?.bare ? 'bare' : 'detached') : entry.name
    const folder = wt === null ? null : folderOf(wt)
    const { prefix, rest } = splitBranch(name)
    const gone = wt !== null && (wt.prunable || wt.bare)
    const draftKey = wt === null ? `branch:${entry.name}` : wt.path
    return (
      <div key={item.key} className="shui-bp-row-wrap">
        {/* biome-ignore lint/a11y/useKeyWithClickEvents: the search field drives the rows from the keyboard */}
        <div
          id={id}
          role="option"
          tabIndex={-1}
          aria-selected={isActive}
          data-active={isActive || undefined}
          onPointerMove={point}
          className="shui-bp-row"
          aria-current={current || undefined}
          aria-disabled={gone || undefined}
          aria-label={[
            name,
            wt === null ? 'no worktree yet' : folder,
            current ? 'current' : null,
            current && head.dirty ? 'uncommitted changes' : null,
            wt?.prunable ? 'folder gone' : null,
          ]
            .filter(Boolean)
            .join(', ')}
          onClick={() => !gone && run(item)}
        >
          {wt === null ? (
            <GitBranch aria-hidden className="shui-bp-icon" />
          ) : (
            <FolderGit2 aria-hidden className="shui-bp-icon" />
          )}
          <span className="shui-bp-label">
            {prefix ? <span className="shui-bp-prefix">{prefix}</span> : null}
            {rest}
          </span>
          {current && head.dirty ? <span className="shui-bp-dirty" aria-hidden /> : null}
          {wt?.prunable ? <span className="shui-bp-meta">gone</span> : null}
          <span className="shui-bp-trail">
            {folder ? <span className="shui-bp-meta shui-bp-folder">{folder}</span> : null}
            {current ? <Check aria-hidden className="shui-bp-check" /> : null}
          </span>
          {rowActions(entry)}
        </div>
        {merging?.path === draftKey && target ? (
          // Keys typed in the form stay out of the picker's own handling.
          // biome-ignore lint/a11y/noStaticElementInteractions: only keeps typing inside the form
          <div className="shui-bp-merge" onKeyDown={(event) => event.key !== 'Escape' && event.stopPropagation()}>
            <MergeForm
              draft={merging}
              target={target}
              busy={busy}
              worktree={wt !== null}
              onChange={setMerging}
              onMerge={() =>
                wt === null
                  ? ops.mergeBranch(entry.name, merging, () => setMerging(null))
                  : ops.merge(wt, merging, () => setMerging(null))
              }
              onCancel={() => setMerging(null)}
            />
          </div>
        ) : null}
      </div>
    )
  }

  const body = (): ReactNode => {
    if (ops.error !== null)
      return (
        <p className="shui-bp-note" data-tone="warn">
          {ops.error}
        </p>
      )
    if (groups === null) {
      return (
        <div className={`shui-bp-skeleton ${uiClasses.pulse}`} aria-label="Reading branches" role="status">
          {[72, 56, 64, 48, 60].map((width) => (
            <span key={width} className="shui-bp-skeleton-row">
              <span className="shui-bp-skeleton-icon" />
              <span className="shui-bp-skeleton-bar" style={{ width: `${width}%` }} />
            </span>
          ))}
        </div>
      )
    }
    if (items.length === 0) return <p className="shui-bp-note">No branch matches</p>
    let index = 0
    const section = (label: string, entries: Entry[], extra?: ReactNode) =>
      entries.length === 0 ? null : (
        // biome-ignore lint/a11y/useSemanticElements: a group of listbox options, not a form's fieldset
        <div className="shui-bp-section" role="group" aria-label={label}>
          {lowered === '' ? (
            <div className="shui-bp-heading" aria-hidden>
              {label}
            </div>
          ) : null}
          {entries.map(() => {
            const item = items[index]
            return row(item, index++)
          })}
          {extra}
        </div>
      )
    return (
      <>
        {section('Worktrees', worktreeRows)}
        {section(
          'Branches',
          branchRows,
          moreBranches > 0 ? (
            <p className="shui-bp-note shui-bp-more">
              {moreBranches} more · type to find {moreBranches === 1 ? 'it' : 'them'}
            </p>
          ) : null,
        )}
        {creatable ? (
          // biome-ignore lint/a11y/useSemanticElements: a group of listbox options, not a form's fieldset
          <div className="shui-bp-section" role="group" aria-label="New branch">
            {row(items[index], index)}
          </div>
        ) : null}
      </>
    )
  }

  const activeItem = items[activeIndex]
  const chipTitle = head.branch ?? 'Detached HEAD'
  const chipLines = [
    head.linked ? `Worktree ${head.worktree}` : 'Main worktree',
    ...(head.dirty ? ['Uncommitted changes'] : []),
    ...(unseenWarning && note ? [note] : []),
  ]

  return (
    <span className="shui-bp-root">
      <Popover open={open} onOpenChange={onOpenChange}>
        <Tooltip>
          <TooltipTrigger
            render={
              <PopoverTrigger
                ref={chipRef}
                className="shui-bp-chip"
                disabled={frozen}
                aria-busy={busy || undefined}
                aria-label={`Branch ${chipTitle}${head.dirty ? ', uncommitted changes' : ''}${unseenWarning ? `. ${note}` : ''}. Switch or create a branch`}
              >
                <GitBranch aria-hidden className="shui-bp-chip-icon" />
                <span className="shui-bp-chip-name">{splitBranch(head.branch ?? 'detached').rest}</span>
                {head.dirty ? <span className="shui-bp-dirty" aria-hidden /> : null}
                {busy ? (
                  <Loader2 aria-hidden className={`shui-bp-chip-icon ${uiClasses.spin}`} />
                ) : unseenWarning ? (
                  <AlertCircle aria-hidden className="shui-bp-chip-icon shui-bp-warn" />
                ) : (
                  <ChevronDown aria-hidden className="shui-bp-chip-icon shui-bp-caret" />
                )}
              </PopoverTrigger>
            }
          />
          {open ? null : (
            <TooltipContent>
              <span className="shui-tip-body">
                <span className="shui-tip-title">{chipTitle}</span>
                {chipLines.map((line) => (
                  <span key={line} className="shui-tip-line">
                    {line}
                  </span>
                ))}
              </span>
            </TooltipContent>
          )}
        </Tooltip>
        <PopoverContent
          side="top"
          align="start"
          sideOffset={6}
          collisionPadding={8}
          className="shui-bp"
          aria-label="Switch branch"
          // A phone keyboard popping up on every tap would hide the list.
          initialFocus={(openType) => (FINE_POINTER || openType === 'keyboard' ? inputRef.current : false)}
        >
          <div className="shui-bp-title">Switch branch</div>
          <div className="shui-bp-search">
            <Search aria-hidden className="shui-bp-search-icon" />
            <input
              ref={inputRef}
              className="shui-bp-input"
              value={query}
              onChange={(event) => {
                setQuery(event.target.value)
                setActive(0)
                setMerging(null)
              }}
              onKeyDown={onKeyDown}
              placeholder="Search or create a branch"
              role="combobox"
              aria-expanded
              aria-controls="shui-bp-list"
              aria-activedescendant={activeItem ? `shui-bp-${activeItem.key}` : undefined}
              aria-autocomplete="list"
              aria-label="Search branches, or name a new one"
              autoComplete="off"
              spellCheck={false}
            />
          </div>
          {note ? (
            <p
              className="shui-bp-note shui-bp-status"
              data-tone={WARNING.test(note) ? 'warn' : undefined}
              role="status"
            >
              {note}
            </p>
          ) : null}
          <div
            ref={listRef}
            id="shui-bp-list"
            className="shui-bp-list"
            role="listbox"
            aria-label={list === null ? 'Branches' : `Branches of ${basename(mainPath)}`}
          >
            {body()}
          </div>
          {activeItem?.kind === 'entry' && activeItem.entry.wt === null && list !== null ? (
            <p className="shui-bp-foot">No worktree yet: opening it makes one</p>
          ) : activeItem?.kind === 'create' && list !== null ? (
            <p className="shui-bp-foot">A new branch from {target ?? 'HEAD'}, in a worktree of its own</p>
          ) : null}
          <div className="shui-bp-actions-foot">
            <button
              type="button"
              className="shui-bp-row shui-bp-create"
              disabled={busy || list === null}
              onClick={() => {
                setOpen(false)
                setNaming(needle)
              }}
            >
              <Plus aria-hidden className="shui-bp-icon" />
              <span className="shui-bp-label">Create branch</span>
            </button>
          </div>
        </PopoverContent>
      </Popover>
      <CreateBranchDialog
        name={naming}
        base={currentBranch ?? target}
        taken={(name) =>
          groups !== null && [...groups.worktrees, ...groups.branches].some((entry) => entry.name === name)
        }
        busy={busy}
        onChange={setNaming}
        onCreate={(name) => ops.create(name, () => setNaming(null), currentBranch ?? undefined)}
        onCancel={() => {
          setNaming(null)
          focusChip()
        }}
      />
      <DeleteBranchDialog
        deleting={ops.deletingBranch}
        target={target}
        onConfirm={() => {
          ops.confirmDeleteBranch()
          focusChip()
        }}
        onCancel={() => {
          ops.cancelDeleteBranch()
          focusChip()
        }}
      />
      <CheckoutQuestionDialog
        question={ops.checkoutQuestion}
        onAnswer={(answer) => {
          ops.answerCheckout(answer)
          focusChip()
        }}
        onCancel={() => {
          ops.cancelCheckout()
          focusChip()
        }}
      />
      <RemoveWorktreeDialog
        removing={ops.removing}
        target={target}
        onConfirm={() => {
          ops.confirmRemove()
          focusChip()
        }}
        onCancel={() => {
          ops.cancelRemove()
          focusChip()
        }}
      />
      <LiveRegion announcement={announcement} />
    </span>
  )
}

/** Name a new branch, started from `base`, in a worktree of its own (the
    chat moves into it, as picking a branch does). */
function CreateBranchDialog({
  name,
  base,
  taken,
  busy,
  onChange,
  onCreate,
  onCancel,
}: {
  name: string | null
  base: string | null
  taken: (name: string) => boolean
  busy: boolean
  onChange: (name: string) => void
  onCreate: (name: string) => void
  onCancel: () => void
}) {
  const trimmed = (name ?? '').trim()
  const problem =
    trimmed === ''
      ? null
      : /\s/.test(trimmed)
        ? 'A branch name has no spaces'
        : taken(trimmed)
          ? 'A branch with this name exists'
          : null
  const ready = trimmed !== '' && problem === null && !busy
  return (
    <Dialog open={name !== null} onOpenChange={(next) => (next ? undefined : onCancel())}>
      <DialogContent className="shui-bp-dialog">
        <form
          className="shui-bp-dialog-form"
          onSubmit={(event) => {
            event.preventDefault()
            if (ready) onCreate(trimmed)
          }}
        >
          <div className="shui-bp-dialog-head">
            <DialogTitle>Create branch</DialogTitle>
            <DialogDescription>
              {base ? `From ${base}, in a worktree of its own` : 'In a worktree of its own'}
            </DialogDescription>
          </div>
          <Input
            value={name ?? ''}
            onChange={onChange}
            placeholder="Branch name"
            aria-label="Branch name"
            aria-invalid={problem !== null || undefined}
            autoComplete="off"
            spellCheck={false}
            readOnly={busy}
            autoFocus
          />
          {problem ? <p className="shui-bp-dialog-error">{problem}</p> : null}
          <div className="shui-bp-dialog-foot">
            <Button type="button" variant="secondary" onClick={onCancel}>
              Cancel
            </Button>
            <Button type="submit" variant="primary" disabled={!ready} aria-busy={busy || undefined}>
              {busy ? 'Creating' : 'Create'}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  )
}

/** GitHub's mark, in the chip's ink (a CSS mask, `.shui-bp-github`): the
    setup it opens ends in publishing the folder to GitHub. */
function GithubMark() {
  return <span aria-hidden className="shui-bp-chip-icon shui-bp-github" />
}

/** A folder in no repository: the button offers to start one, in the IDE's
    own setup (git init, then backing it up on GitHub if wanted). */
function CreateRepository({
  host,
  dir,
  frozen,
  className,
}: {
  host: Host
  dir: string
  frozen: boolean
  className: string
}) {
  const [open, setOpen] = useState(false)
  return (
    <span className="shui-bp-root">
      <button
        type="button"
        className={className}
        disabled={frozen}
        aria-label="This folder has no git repository. Create one"
        onClick={() => setOpen(true)}
      >
        <GithubMark />
        <span className="shui-bp-chip-name">Create repository</span>
      </button>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent className="shui-bp-repo-dialog" aria-label="Create repository">
          {open ? (
            <RepoSetup
              host={host}
              root={dir}
              start="init"
              // The branch comes once the worker sees the new `.git`.
              onInitialized={() => undefined}
              onClose={() => setOpen(false)}
            />
          ) : null}
        </DialogContent>
      </Dialog>
    </span>
  )
}
