// From T3 Code (MIT), see ade/NOTICE.
import { useDiffPrefs } from '@iii-workers/editor-prefs'
import {
  ChevronsDownUp,
  ChevronsUpDown,
  FolderTree,
  Settings2,
} from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { IconButton } from '@/components/ui/IconButton'
import { SearchField } from '@/components/ui/SearchField'
import { Hint } from '../../list/hint'
import { MetaLine, SizeStat } from '../../list/presentation'
import type { ChangedFile } from '../../types'
import { ChangeBreakdownGrid } from './ChangeBreakdownGrid'
import { isCounted, isTestChangedFile } from './change-kinds'
import { FileTree } from './FileTree'
import { matchesSearch } from './tree'

export interface TreeProps {
  files: readonly ChangedFile[]
  current: string | null
  isViewed: (file: ChangedFile) => boolean
  onSelect: (path: string) => void
}

export function CodeToolbar({
  tree,
  files,
  commits,
  total,
  size,
  viewed,
  narrow,
  treeOpen,
  onTreeOpen,
  allFolded,
  onFoldAll,
  wrap,
  onWrap,
  hideWhitespace,
  onHideWhitespace,
  onHideViewed,
}: {
  tree: TreeProps
  /** All that were read, also those the tree leaves out. */
  files: readonly ChangedFile[]
  /** Which commit is shown. */
  commits: ReactNode
  /** All files, also those not read yet. */
  /** Not known before the last part of one commit. */
  total: number | null
  size: { additions: number; deletions: number } | null
  /** `null` where the service has no ticks. */
  viewed: {
    count: number
    /** `null`: of all files. */
    of: number | null
  } | null
  narrow: boolean
  treeOpen: boolean
  onTreeOpen: (open: boolean) => void
  allFolded: boolean
  onFoldAll: (folded: boolean) => void
  wrap: boolean
  onWrap: (wrap: boolean) => void
  hideWhitespace: boolean
  onHideWhitespace: (hide: boolean) => void
  onHideViewed: (hide: boolean) => void
}) {
  const [{ diffLayout, diffHideTestFiles, diffHideViewedFiles }, setPrefs] =
    useDiffPrefs()
  const hidden = files.length - tree.files.length
  return (
    <div className="flex min-h-10 shrink-0 items-center gap-1 border-b border-border px-3 text-xs text-ink-faint">
      {commits}
      <MetaLine className="mr-auto overflow-hidden">
        <span className="shrink-0 tabular-nums">
          {total === null
            ? `${files.length} files so far`
            : `${files.length < total ? `${files.length} of ` : ''}${total} ${total === 1 ? 'file' : 'files'}`}
        </span>
        {hidden > 0 ? (
          <span className="shrink-0 tabular-nums">{hidden} hidden</span>
        ) : null}
        {size && files.every(isCounted) ? (
          <Hint label={<ChangeBreakdownGrid files={files} />}>
            <SizeStat size={size} />
          </Hint>
        ) : size ? (
          <SizeStat size={size} />
        ) : null}
        {viewed === null ? null : (
          <span className="truncate tabular-nums">
            {viewed.count} /{' '}
            {viewed.of === null
              ? (total ?? files.length)
              : `${viewed.of}${files.length === total ? '' : '+'}`}{' '}
            viewed
          </span>
        )}
      </MetaLine>
      <DropdownMenu>
        <DropdownMenuTrigger
          render={
            <IconButton size="sm" label="Diff options" tooltip={false}>
              <Settings2 />
            </IconButton>
          }
        />
        <DropdownMenuContent align="end" className="w-56">
          <DropdownMenuCheckboxItem
            checked={diffLayout === 'split'}
            onCheckedChange={(split) =>
              setPrefs({ diffLayout: split ? 'split' : 'stacked' })
            }
          >
            Side by side
          </DropdownMenuCheckboxItem>
          <DropdownMenuCheckboxItem checked={wrap} onCheckedChange={onWrap}>
            Wrap lines
          </DropdownMenuCheckboxItem>
          <DropdownMenuCheckboxItem
            checked={hideWhitespace}
            onCheckedChange={onHideWhitespace}
          >
            Hide whitespace changes
          </DropdownMenuCheckboxItem>
          {files.some(({ path }) => isTestChangedFile(path)) ? (
            <DropdownMenuCheckboxItem
              checked={diffHideTestFiles}
              onCheckedChange={(hide) => setPrefs({ diffHideTestFiles: hide })}
            >
              Hide test files
            </DropdownMenuCheckboxItem>
          ) : null}
          {viewed === null ? null : (
            <DropdownMenuCheckboxItem
              checked={diffHideViewedFiles}
              onCheckedChange={onHideViewed}
            >
              Hide viewed files
            </DropdownMenuCheckboxItem>
          )}
        </DropdownMenuContent>
      </DropdownMenu>
      <IconButton
        size="sm"
        label={allFolded ? 'Unfold all files' : 'Fold all files'}
        onClick={() => onFoldAll(!allFolded)}
      >
        {allFolded ? <ChevronsUpDown /> : <ChevronsDownUp />}
      </IconButton>
      {narrow ? (
        <FileMenu tree={tree} all={total !== null && files.length >= total} />
      ) : (
        <IconButton
          size="sm"
          label={treeOpen ? 'Hide the files' : 'Show the files'}
          aria-pressed={treeOpen}
          onClick={() => onTreeOpen(!treeOpen)}
        >
          <FolderTree />
        </IconButton>
      )}
    </div>
  )
}

/** The tree where there is no room beside the diff. */
function FileMenu({ tree, all }: { tree: TreeProps; all: boolean }) {
  const [open, setOpen] = useState(false)
  const [search, setSearch] = useState('')
  const files = tree.files.filter(({ path }) => matchesSearch(path, search))
  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        setOpen(next)
        setSearch('')
      }}
    >
      <PopoverTrigger
        render={
          <IconButton size="sm" label="Files" tooltip={false}>
            <FolderTree />
          </IconButton>
        }
      />
      <PopoverContent align="end" className="w-80 max-w-[calc(100vw-1.5rem)]">
        <SearchField
          value={search}
          onChange={setSearch}
          aria-label="Search the files"
          placeholder="Search the files"
        />
        <div className="max-h-80 overflow-y-auto">
          {files.length > 0 ? (
            <FileTree
              {...tree}
              files={files}
              onSelect={(path) => {
                setOpen(false)
                tree.onSelect(path)
              }}
            />
          ) : (
            <p className="px-2 py-1 text-xs text-ink-faint">
              No file with that name.
            </p>
          )}
        </div>
        {all ? null : (
          <p className="px-2 text-xs text-ink-faint">
            More files come as you read on.
          </p>
        )}
      </PopoverContent>
    </Popover>
  )
}
