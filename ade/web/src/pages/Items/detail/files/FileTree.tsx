// From T3 Code (MIT), see ade/NOTICE.
import uiClasses from '@iii-dev/console-ui/ui-classes'
import { Check, ChevronDown, ChevronRight } from '@iii-workers/icons'
import { type CSSProperties, type KeyboardEvent, useRef, useState } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import { SizeStat } from '../../list/presentation'
import type { ChangedFile } from '../../types'
import { type TreeRow, treeRows } from './tree'

const LOOK: Record<
  ChangedFile['status'],
  { letter: string; word: string; tone: string }
> = {
  added: { letter: 'A', word: 'added', tone: 'text-diff-addition' },
  removed: { letter: 'D', word: 'deleted', tone: 'text-diff-deletion' },
  modified: { letter: 'M', word: 'modified', tone: 'text-warn' },
  changed: { letter: 'M', word: 'modified', tone: 'text-warn' },
  renamed: { letter: 'R', word: 'renamed', tone: 'text-glyph-blue' },
  copied: { letter: 'C', word: 'copied', tone: 'text-glyph-blue' },
}

export function FileTree({
  files,
  current,
  isViewed,
  onSelect,
}: {
  files: readonly ChangedFile[]
  /** The file in sight. */
  current: string | null
  isViewed: (file: ChangedFile) => boolean
  onSelect: (path: string) => void
}) {
  const [closed, setClosed] = useState<ReadonlySet<string>>(new Set())
  const [focused, setFocused] = useState<string | null>(null)
  const list = useRef<HTMLDivElement>(null)
  const rows = treeRows(files, closed)
  // One stop for the Tab key; the arrows do the rest.
  const stop =
    rows.find(({ path }) => path === focused) ??
    rows.find(({ path }) => path === current) ??
    rows[0]

  const setOpen = (path: string, open: boolean) =>
    setClosed((now) => {
      const next = new Set(now)
      if (open) next.delete(path)
      else next.add(path)
      return next
    })
  const press = (row: TreeRow) =>
    row.kind === 'folder' ? setOpen(row.path, !row.open) : onSelect(row.path)
  const focus = (index: number) =>
    list.current
      ?.querySelectorAll<HTMLElement>('[role=treeitem]')
      [index]?.focus()

  const onKeyDown = (event: KeyboardEvent, row: TreeRow, index: number) => {
    const parent = rows
      .slice(0, index)
      .map(({ depth }) => depth < row.depth)
      .lastIndexOf(true)
    const isOpen = row.kind === 'folder' && row.open
    switch (event.key) {
      case 'ArrowDown':
        focus(index + 1)
        break
      case 'ArrowUp':
        focus(index - 1)
        break
      case 'Home':
        focus(0)
        break
      case 'End':
        focus(rows.length - 1)
        break
      case 'ArrowRight':
        if (isOpen) focus(index + 1)
        else if (row.kind === 'folder') setOpen(row.path, true)
        break
      case 'ArrowLeft':
        if (isOpen) setOpen(row.path, false)
        else focus(parent)
        break
      default:
        return
    }
    event.preventDefault()
  }

  return (
    <div
      ref={list}
      role="tree"
      aria-label="Changed files"
      className={uiClasses.tree}
    >
      {rows.map((row, index) => (
        <Pressable
          key={row.path}
          role="treeitem"
          aria-level={row.depth + 1}
          aria-expanded={row.kind === 'folder' ? row.open : undefined}
          aria-selected={row.path === current}
          tabIndex={row === stop ? 0 : -1}
          title={row.path}
          className={uiClasses.treeItem}
          style={{ '--iii-ui-tree-depth': row.depth } as CSSProperties}
          onFocus={() => setFocused(row.path)}
          onKeyDown={(event) => onKeyDown(event, row, index)}
          onClick={() => press(row)}
        >
          {row.kind === 'folder' ? (
            <>
              <span className={uiClasses.treeItemIcon}>
                {row.open ? <ChevronDown /> : <ChevronRight />}
              </span>
              <span className={uiClasses.treeItemLabel}>{row.name}</span>
            </>
          ) : (
            <FileRow row={row} viewed={isViewed(row.file)} />
          )}
        </Pressable>
      ))}
    </div>
  )
}

function FileRow({
  row: { file, name },
  viewed,
}: {
  row: Extract<TreeRow, { kind: 'file' }>
  viewed: boolean
}) {
  const { letter, word, tone } = LOOK[file.status]
  return (
    <>
      <span
        role="img"
        aria-label={word}
        className={cn(uiClasses.treeItemIcon, 'font-mono text-meta', tone)}
      >
        <span className={tone}>{letter}</span>
      </span>
      <span className={cn(uiClasses.treeItemLabel, viewed && 'opacity-60')}>
        {name}
      </span>
      <span className="ml-auto flex shrink-0 items-center gap-1.5 pl-2 text-meta">
        <SizeStat size={file} />
        {viewed ? (
          <Check role="img" aria-label="viewed" className="size-4" />
        ) : null}
      </span>
    </>
  )
}
