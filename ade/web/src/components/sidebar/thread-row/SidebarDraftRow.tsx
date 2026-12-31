/**
 * From T3 Code (apps/web/src/components/sidebar/SidebarDraftBlock.tsx at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the list brings the drafts and their first words, and says
 * how tall they are. One line in the compact list. A draft has no menu, its one
 * action is Discard, and one that only lives in this tab says so.
 */
import { SquarePen, X } from '@iii-workers/icons'
import { type CSSProperties, type KeyboardEvent, useState } from 'react'
import { HarnessMark } from '@/components/chat/HarnessMark'
import { tildePath } from '@/lib/backend/projects'
import { textDirection } from '@/lib/text-direction'
import { cn } from '@/lib/utils'
import { SidebarProjectMark } from './SidebarProjectMark'
import type { SidebarProviderEntry } from './SidebarProviderStack'
import { CompactIcon } from './SidebarRowItem'
import { RowButton } from './SidebarStatusSlot'
import { CARD_GAP_PX } from './sidebarRowLines'
import type { SidebarRowProject } from './types'
import {
  makeWorkspaceFileDropHandlers,
  setFileDragActive,
} from './workspaceFileDrop'

export interface SidebarDraftRowProps {
  draftId: string
  /** Its first words, or how many files wait in it. */
  preview: string
  project: SidebarRowProject | null
  /** The harness it will run on, named where it has no project. */
  harness?: SidebarProviderEntry
  /** The model it will run on, named where it has neither. */
  modelLabel?: string | null
  isActive: boolean
  /** The browser had no room for it: it goes when this tab closes. */
  onlyInTab?: boolean
  /** One line instead of the card. */
  compact?: boolean
  touch?: boolean
  /** Its place in the list in px at the 16px default (`draftCardHeight`). */
  height: number
  onNavigate: () => void
  /** `keyboard`: the button had the focus, and is gone with the row. */
  onDiscard?: (keyboard: boolean) => void
  onFileDrop?: (files: File[]) => void
}

export function SidebarDraftRow({
  draftId,
  preview,
  project,
  harness,
  modelLabel,
  isActive,
  onlyInTab = false,
  compact = false,
  touch = false,
  height,
  onNavigate,
  onDiscard,
  onFileDrop,
}: SidebarDraftRowProps) {
  const [isFileDragOver, setIsFileDragOver] = useState(false)
  const files = onFileDrop
    ? makeWorkspaceFileDropHandlers({
        setDragActive: (active) => setFileDragActive(setIsFileDragOver, active),
        addFiles: onFileDrop,
      })
    : null
  const state = [
    'Not sent',
    project ? (project.path ? tildePath(project.path) : project.name) : null,
    harness?.name,
    project || harness ? null : modelLabel,
    onlyInTab
      ? 'This browser has no room to keep it: it is lost when this tab closes'
      : null,
  ]
    .filter(Boolean)
    .join(' · ')
  const handleKeyDown = (event: KeyboardEvent) => {
    // Keys on the discard button belong to the button.
    if (event.target !== event.currentTarget) return
    if (event.key !== 'Enter' && event.key !== ' ') return
    event.preventDefault()
    onNavigate()
  }
  const pen = (
    <CompactIcon label="Unsent draft" tip={state} className="text-warn-strong">
      <SquarePen aria-hidden className="size-4" />
    </CompactIcon>
  )
  const words = (
    <span
      className="min-w-0 truncate text-start text-sm font-medium text-ink/90"
      dir={textDirection(preview)}
    >
      {preview}
    </span>
  )
  const discard = onDiscard ? (
    <span
      className={cn(
        'ml-auto flex shrink-0 items-center transition-opacity',
        !touch &&
          'pointer-events-none opacity-0 has-[:focus-visible]:pointer-events-auto has-[:focus-visible]:opacity-100 group-hover/sidebar-row:pointer-events-auto group-hover/sidebar-row:opacity-100',
      )}
    >
      <RowButton
        name={`discard draft ${preview}`}
        label="Discard draft"
        touch={touch}
        onClick={(event) => {
          event.stopPropagation()
          onDiscard(event.detail === 0)
        }}
      >
        <X aria-hidden className="size-4" />
      </RowButton>
    </span>
  ) : null
  return (
    <div className={cn(!compact && 'py-0.5')} {...files}>
      {/* biome-ignore lint/a11y/useSemanticElements: the row holds the discard button; a real button element would nest them. */}
      <div
        role="button"
        tabIndex={0}
        aria-label={`open draft ${preview}`}
        aria-description={state}
        aria-current={isActive ? 'page' : undefined}
        data-unsent-chat={draftId}
        data-row-variant={compact ? 'folder' : 'card'}
        className={cn(
          'group/sidebar-row relative w-full cursor-pointer overflow-hidden rounded-md text-left font-inter outline-none select-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset',
          isActive
            ? 'bg-surface-selected forced-colors:outline-2 forced-colors:-outline-offset-2 forced-colors:outline-solid'
            : 'bg-warn/4 hover:bg-warn/8',
          isFileDragOver && 'ring-1 ring-ring ring-inset',
          'h-(--sidebar-card-height)',
          compact ? 'flex items-center gap-2.5 px-2.5' : 'px-2.5 py-2',
        )}
        style={
          {
            '--sidebar-card-height': `${(compact ? height : height - CARD_GAP_PX) / 16}rem`,
          } as CSSProperties
        }
        onClick={onNavigate}
        onKeyDown={handleKeyDown}
      >
        {compact ? (
          <>
            {pen}
            {words}
            {discard}
          </>
        ) : (
          <>
            <div className="flex h-5 min-w-0 items-center gap-1.5">
              {pen}
              {project ? <SidebarProjectMark project={project} /> : null}
              {harness ? (
                <span aria-hidden className="inline-flex shrink-0 opacity-60">
                  <HarnessMark harness={harness} />
                </span>
              ) : null}
              <span
                aria-hidden={!project || undefined}
                className="min-w-0 flex-1 truncate text-xs font-medium text-ink-faint"
                dir={textDirection(project?.name ?? '')}
              >
                {project?.name ?? harness?.name ?? modelLabel}
              </span>
              {discard}
            </div>
            <div className="mt-0.5 flex min-w-0">{words}</div>
          </>
        )}
      </div>
    </div>
  )
}
