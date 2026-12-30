/* The editor tab strip: file tabs and diff tabs side by side with VS
   Code's semantics and chrome. A file tab shows its type icon and the
   name coloured by Git status; a diff tab shows the same name with a
   small chip naming what it compares (Staged, Changes, a turn, a
   revision), so two diffs of one file read apart at a glance. A file as
   a commit left it reads `name @ abc1234`. Preview
   tabs are italic, a dirty file shows a dot where the close button sits,
   middle-click closes, the wheel scrolls the strip, and a right-click
   menu carries the usual close verbs plus copy path, reveal and compare.
   The terminal, when docked in the editor area, is one more tab. */

import { Tooltip, TooltipContent, TooltipTrigger } from '@iii-dev/console-ui'
import { Ellipsis, GitBranch, GitCompareArrows, SquareTerminal, X } from '@iii-workers/icons'
import { memo, useCallback, useEffect, useRef } from 'react'
import { anchorFromEvent, type ContextMenuItem, useContextMenu } from './ContextMenu'
import { diffSourceLabel } from './diff-source'
import { FileTypeIcon } from './file-type-icon'
import type { GitFileStatus } from './git'
import { shortRef as shortName } from './git-log-window'
import { basename } from './paths'
import type { OpenTab, TabsState } from './tabs'

export interface EditorTabsTerminal {
  title: string
  active: boolean
  onActivate: () => void
  onClose: () => void
}

interface EditorTabsProps {
  tabs: TabsState
  /** File paths with unsaved edits. */
  dirtyPaths: ReadonlySet<string>
  /** File paths whose file is gone from disk (`missing-files.ts`). */
  missingPaths?: ReadonlySet<string>
  /** False while the main pane shows the terminal: no tab reads selected. */
  tabVisible: boolean
  gitStatus: ReadonlyMap<string, GitFileStatus>
  /** Turn titles by id, for diff tabs of a turn. */
  turnTitles: ReadonlyMap<string, string>
  terminal: EditorTabsTerminal | null
  onActivate: (id: string) => void
  onClose: (id: string) => void
  onPin: (id: string) => void
  onCloseOthers: (id: string) => void
  onCloseRight: (id: string) => void
  onCloseSaved: () => void
  onCloseAll: () => void
  onReveal: (path: string) => void
  onCopyPath: (path: string, absolute: boolean) => void
  onDownload: (path: string) => void
  onCompare: (path: string) => void
  onOpenFile: (path: string) => void
}

function EditorTabsView({
  tabs,
  dirtyPaths,
  missingPaths,
  tabVisible,
  gitStatus,
  turnTitles,
  terminal,
  onActivate,
  onClose,
  onPin,
  onCloseOthers,
  onCloseRight,
  onCloseSaved,
  onCloseAll,
  onReveal,
  onCopyPath,
  onDownload,
  onCompare,
  onOpenFile,
}: EditorTabsProps) {
  const stripRef = useRef<HTMLDivElement>(null)
  const menu = useContextMenu()

  useEffect(() => {
    if (!tabVisible || tabs.active === null) return
    const strip = stripRef.current
    const el = strip?.querySelector<HTMLElement>(`[data-tab-id="${CSS.escape(tabs.active)}"]`)
    el?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }, [tabs.active, tabVisible])

  const itemsFor = useCallback(
    (tab: OpenTab): ContextMenuItem[] => {
      const index = tabs.tabs.findIndex((t) => t.id === tab.id)
      const hasRight = index !== -1 && index < tabs.tabs.length - 1
      const path = tab.target.path
      // A commit's file outside the IDE's folder: a diff, nothing to open.
      const outside = path.startsWith('../')
      const closing: ContextMenuItem[] = [
        { id: 'close', label: 'Close', onSelect: () => onClose(tab.id) },
        {
          id: 'close-others',
          label: 'Close others',
          disabled: tabs.tabs.length < 2,
          onSelect: () => onCloseOthers(tab.id),
        },
        { id: 'close-right', label: 'Close to the right', disabled: !hasRight, onSelect: () => onCloseRight(tab.id) },
        { id: 'close-saved', label: 'Close saved', onSelect: onCloseSaved },
        { id: 'close-all', label: 'Close all', onSelect: onCloseAll },
      ]
      // A comparison names no file: closing is all it takes.
      if (tab.target.kind === 'compare') return closing
      return [
        { id: 'close', label: 'Close', onSelect: () => onClose(tab.id) },
        {
          id: 'close-others',
          label: 'Close others',
          disabled: tabs.tabs.length < 2,
          onSelect: () => onCloseOthers(tab.id),
        },
        { id: 'close-right', label: 'Close to the right', disabled: !hasRight, onSelect: () => onCloseRight(tab.id) },
        { id: 'close-saved', label: 'Close saved', onSelect: onCloseSaved },
        { id: 'close-all', label: 'Close all', onSelect: onCloseAll },
        { type: 'separator', id: 's1' },
        ...(!tab.pinned
          ? [{ id: 'keep', label: 'Keep open', onSelect: () => onPin(tab.id) } satisfies ContextMenuItem]
          : []),
        ...(tab.target.kind !== 'file' && !outside
          ? [{ id: 'open-file', label: 'Open the file', onSelect: () => onOpenFile(path) } satisfies ContextMenuItem]
          : []),
        { id: 'copy-path', label: 'Copy path', onSelect: () => onCopyPath(path, true) },
        { id: 'copy-rel', label: 'Copy relative path', onSelect: () => onCopyPath(path, false) },
        // Of a diff or an old revision this would be another text than shown.
        ...(tab.target.kind === 'file'
          ? [
              {
                id: 'download',
                label: dirtyPaths.has(path) ? 'Download the saved file' : 'Download',
                onSelect: () => onDownload(path),
              } satisfies ContextMenuItem,
            ]
          : []),
        { type: 'separator', id: 's2' },
        { id: 'reveal', label: 'Reveal in explorer', disabled: outside, onSelect: () => onReveal(path) },
        { id: 'compare', label: 'Compare with', disabled: outside, onSelect: () => onCompare(path) },
      ]
    },
    [
      tabs.tabs,
      onClose,
      onCloseOthers,
      onCloseRight,
      onCloseSaved,
      onCloseAll,
      onPin,
      onCopyPath,
      onDownload,
      onReveal,
      onCompare,
      onOpenFile,
      dirtyPaths,
    ],
  )

  const activeOpenTab = tabs.tabs.find((tab) => tab.id === tabs.active) ?? null
  return (
    <div className="shui-editor-tabbar">
    <div
      ref={stripRef}
      className="shui-editor-tabs"
      role="tablist"
      onWheel={(event) => {
        const strip = stripRef.current
        if (!strip || event.deltaX !== 0 || event.deltaY === 0) return
        strip.scrollLeft += event.deltaY
      }}
    >
      {tabs.tabs.map((tab) => {
        const active = tabVisible && tab.id === tabs.active
        const path = tab.target.path
        const isFile = tab.target.kind === 'file'
        const dirty = isFile && dirtyPaths.has(path)
        const missing = isFile && (missingPaths?.has(path) ?? false)
        // A commit's version never changes: the working copy's status is not its own.
        const status = tab.target.kind === 'revision' ? undefined : gitStatus.get(path)
        const compare = tab.target.kind === 'compare' ? tab.target : null
        const name = compare ? `Compare: ${shortName(compare.ref)} and ${shortName(compare.against)}` : basename(path)
        const revision = tab.target.kind === 'revision' ? tab.target.sha.slice(0, 7) : null
        const label = revision === null ? name : `${name} @ ${revision}`
        const chip =
          tab.target.kind === 'diff'
            ? diffSourceLabel(
                tab.target.source,
                tab.target.source.type === 'turn' ? turnTitles.get(tab.target.source.turnId) : undefined,
              )
            : null
        return (
          // biome-ignore lint/a11y/noStaticElementInteractions: the wrapper relays right/middle clicks for its tab button
          <div
            key={tab.id}
            data-tab-id={tab.id}
            data-status={status}
            data-kind={tab.target.kind}
            className={`shui-etab${active ? ' active' : ''}${tab.pinned ? '' : ' preview'}${dirty ? ' dirty' : ''}${missing ? ' missing' : ''}`}
            onContextMenu={(event) => {
              event.preventDefault()
              menu.open(anchorFromEvent(event), itemsFor(tab))
            }}
            onAuxClick={(event) => {
              if (event.button === 1) {
                event.preventDefault()
                onClose(tab.id)
              }
            }}
          >
            <button
              type="button"
              className="open"
              role="tab"
              aria-selected={active}
              title={
                compare
                  ? `${name}: the commits each has that the other lacks`
                  : missing
                    ? `${path} (not found on disk)`
                    : chip
                      ? `${path} (${chip})`
                      : revision !== null
                        ? `${path} @ ${revision} (read-only)`
                        : path
              }
              onClick={() => onActivate(tab.id)}
              onDoubleClick={() => onPin(tab.id)}
            >
              {tab.target.kind === 'compare' ? (
                <GitBranch aria-hidden className="shui-etab-icon diff" />
              ) : tab.target.kind === 'diff' ? (
                <GitCompareArrows aria-hidden className="shui-etab-icon diff" />
              ) : (
                <FileTypeIcon path={path} className="shui-etab-file-icon" />
              )}
              <span className="label">{label}</span>
              {chip ? <span className="shui-etab-chip">{chip}</span> : null}
            </button>
            <Tooltip>
              <TooltipTrigger
                render={
                  <button
                    type="button"
                    className="close"
                    aria-label={`close ${label}`}
                    onClick={(event) => {
                      event.stopPropagation()
                      onClose(tab.id)
                    }}
                  >
                    <X aria-hidden className="shui-x-icon" />
                  </button>
                }
              />
              <TooltipContent side="bottom">{dirty ? `Close ${name} (unsaved changes)` : `Close ${label}`}</TooltipContent>
            </Tooltip>
          </div>
        )
      })}
      {terminal ? (
        <div className={`shui-etab terminal${terminal.active ? ' active' : ''}`}>
          <button
            type="button"
            className="open"
            role="tab"
            aria-selected={terminal.active}
            onClick={terminal.onActivate}
          >
            <SquareTerminal aria-hidden className="shui-etab-icon" />
            <span className="label">{terminal.title}</span>
          </button>
          <Tooltip>
            <TooltipTrigger
              render={
                <button type="button" className="close" aria-label="Close terminal" onClick={terminal.onClose}>
                  <X aria-hidden className="shui-x-icon" />
                </button>
              }
            />
            <TooltipContent side="bottom">Close terminal</TooltipContent>
          </Tooltip>
        </div>
      ) : null}
    </div>
      {/* VS Code's group actions at the strip's end: the ⋯ holds what a
          right click on the active tab offers (close others / saved / all,
          copy path, reveal, compare), for people who never right-click. */}
      {tabs.tabs.length > 0 ? (
        <div className="shui-editor-tabbar-actions">
          <Tooltip>
            <TooltipTrigger
              render={
                <button
                  type="button"
                  className="shui-editor-tabbar-btn"
                  aria-label="More editor actions"
                  aria-haspopup="menu"
                  onClick={(event) =>
                    menu.open(
                      anchorFromEvent({ currentTarget: event.currentTarget }),
                      activeOpenTab
                        ? itemsFor(activeOpenTab)
                        : [
                            { id: 'close-saved', label: 'Close saved', onSelect: onCloseSaved },
                            { id: 'close-all', label: 'Close all', onSelect: onCloseAll },
                          ],
                    )
                  }
                >
                  <Ellipsis aria-hidden />
                </button>
              }
            />
            <TooltipContent side="bottom">More editor actions</TooltipContent>
          </Tooltip>
        </div>
      ) : null}
      {menu.element}
    </div>
  )
}

/** Memoized: the page re-renders often, and this only when its props change. */
export const EditorTabs = memo(EditorTabsView)
