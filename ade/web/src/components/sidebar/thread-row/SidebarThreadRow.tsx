/**
 * From T3 Code (apps/web/src/components/sidebar/SidebarThreadRow.tsx at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: everything comes in as props, nothing from a store; the
 * console's tokens and tooltip. The list around it keeps its own ways, so the
 * row takes them in: `controls` (its pin, clock, archive and ⋯, where T3 has
 * snooze and settle), `tag`, `caret`, `surfaceProps` (drag, names, test hooks).
 * Renaming opens the details dialog, so there is no field in the row. Left out:
 * outline rows, jump hints and settle.
 */
import { Pin, PinOff, SquarePen } from '@iii-workers/icons'
import {
  type CSSProperties,
  type KeyboardEvent,
  type MouseEvent,
  useState,
} from 'react'
import { SnoozeWakeLabel } from '@/components/chat/SnoozeMenu'
import { ProjectDot } from '@/components/projects/ProjectDot'
import type { SidebarRowItemId } from '@/lib/sidebar-row-layout'
import { textDirection } from '@/lib/text-direction'
import { cn } from '@/lib/utils'
import { CompactIcon, SidebarRowItems } from './SidebarRowItem'
import { RowButton, SidebarStatusSlot, swallow } from './SidebarStatusSlot'
import { SidebarThreadTooltip } from './SidebarThreadTooltip'
import { sidebarRowContent } from './sidebarRowContent'
import {
  CARD_GAP_PX,
  namesHarness,
  resolveSidebarRowShape,
  sidebarRowItemFlexClassName,
} from './sidebarRowLines'
import { ThreadHoverCardTrigger } from './ThreadHoverCard'
import {
  RelativeTimeLabel,
  resolveSidebarThreadStatus,
  ThreadTopStatusLabel,
  WokeLabel,
} from './ThreadTopStatus'
import {
  resolveThreadActivityTimestamp,
  shouldRecedeThreadListRow,
} from './threadStatus'
import type { SidebarThreadRowProps } from './types'
import {
  makeWorkspaceFileDropHandlers,
  setFileDragActive,
} from './workspaceFileDrop'
import './thread-row.css'

/* A clipped line keeps room past its right edge without moving its items: for
   the focus ring of a badge that ends it, and for a finger. */
const LINE_END_ROOM = '-mr-0.75 pr-0.75'

export function SidebarThreadRow(props: SidebarThreadRowProps) {
  const {
    thread,
    variant,
    layout,
    project,
    isActive = false,
    isSelected = false,
    isPinned = false,
    isSettled = false,
    unsentDraft,
    preview = false,
    touch = false,
    controlsHeld = false,
    surfaceProps,
  } = props
  const [isFileDragOver, setIsFileDragOver] = useState(false)
  const { isUnread, status, topStatus } = resolveSidebarThreadStatus(thread)
  const shouldRecede = shouldRecedeThreadListRow({ status, isUnread, isActive })
  const content = sidebarRowContent(props)
  const shape = resolveSidebarRowShape({ variant, layout, content, touch })
  const { lines, titleLine, titleGrows, titleWraps, titleStretches } = shape

  const { onFileDropThreads } = props
  const files =
    onFileDropThreads && !preview
      ? makeWorkspaceFileDropHandlers({
          setDragActive: (active) =>
            setFileDragActive(setIsFileDragOver, active),
          addFiles: onFileDropThreads,
        })
      : null
  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.target !== event.currentTarget) return
    surfaceProps?.onKeyDown?.(event)
    if (event.defaultPrevented) return
    if (event.key === 'F2') {
      event.preventDefault()
      props.onStartRename?.()
    } else if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault()
      props.onThreadClick?.(event)
    }
  }
  const handleDoubleClick = (event: MouseEvent) => {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
    if ((event.target as HTMLElement).closest('button, a, input')) return
    event.preventDefault()
    props.onStartRename?.()
  }

  const title = (
    <span
      data-row-title=""
      className={cn(
        'text-start text-sm',
        sidebarRowItemFlexClassName(
          { id: 'title', form: null },
          titleStretches,
        ),
        // Beside a status in words it is the title that gives way.
        variant === 'folder-multiline' && 'min-w-0',
        shouldRecede ? 'font-normal' : 'font-medium',
        titleWraps ? 'line-clamp-2 break-words whitespace-normal' : 'truncate',
        'group-hover/sidebar-row:text-ink group-focus-visible/sidebar-row:text-ink',
        isSettled && !isActive && status !== 'input'
          ? 'text-ink-faint'
          : shouldRecede
            ? 'text-ink/75'
            : 'text-ink',
      )}
      dir={textDirection(thread.title)}
    >
      {thread.title}
    </span>
  )
  // The status takes the time's place, wherever the layout puts the time.
  const saysMore = Boolean(props.snooze || topStatus || props.hasWoken)
  const time = props.snooze ? (
    <SnoozeWakeLabel until={props.snooze.until} />
  ) : topStatus ? (
    <ThreadTopStatusLabel
      topStatus={topStatus}
      status={status}
      thread={thread}
    />
  ) : props.hasWoken ? (
    <WokeLabel />
  ) : (
    <RelativeTimeLabel timestamp={resolveThreadActivityTimestamp(thread)} />
  )
  const items = (tokens: Parameters<typeof SidebarRowItems>[0]['tokens']) => (
    <SidebarRowItems
      tokens={tokens}
      content={content}
      row={props}
      titleStretches={titleStretches}
      title={title}
      time={time}
    />
  )

  const draftIndicator = unsentDraft ? (
    <CompactIcon
      label="Unsent draft"
      tip={`Not sent: ${unsentDraft}`}
      className="text-warn-strong"
    >
      <SquarePen aria-hidden className="size-4" />
    </CompactIcon>
  ) : null
  // Only a mark on one line, where the middle of the row belongs to its title:
  // Unpin is in the menu.
  const canUnpin = variant === 'card' && props.onUnpin !== undefined
  const pinIndicator = !isPinned ? null : canUnpin ? (
    <RowButton
      name={`unpin ${thread.title}`}
      label="Unpin"
      onClick={swallow(props.onUnpin)}
      // Over the caret's touch target, which reaches under it.
      className="group/unpin relative"
    >
      <Pin
        aria-hidden
        className="size-4 group-hover/unpin:hidden group-focus-visible/unpin:hidden"
      />
      <PinOff
        aria-hidden
        className="hidden size-4 group-hover/unpin:block group-focus-visible/unpin:block"
      />
    </RowButton>
  ) : (
    <Pin
      role="img"
      aria-label="Pinned"
      className="size-4 shrink-0 text-ink-ghost"
    />
  )

  // A time that ends the top line sits in the status slot, where hover swaps it for row controls.
  // Read from the layout: agents folded in from another line join after it.
  const shows = (id: SidebarRowItemId) =>
    !layout.hidden.some((token) => token.id === id)
  const slotTime =
    layout.top.at(-1)?.id === 'time' ? layout.top.at(-1) : undefined
  // One-line rows and those under a project always show it there. A hidden time leaves the status in
  // the corner, so a status never goes missing.
  const ownsTime =
    variant === 'folder-multiline'
      ? props.underProject || shows('time')
      : variant !== 'card' || slotTime !== undefined
  const slot = ownsTime || (saysMore && !shows('time')) ? time : null
  const statusSlot = <SidebarStatusSlot row={props}>{slot}</SidebarStatusSlot>

  const metaLine =
    lines.bottom === null ? null : (
      <div
        data-row-line="bottom"
        className={cn(
          // A kept line holds its height with nothing on it.
          'mt-0.5 flex min-h-4 min-w-0 items-center gap-1.5 overflow-x-clip text-xs text-ink-faint',
          LINE_END_ROOM,
          variant === 'card' &&
            titleLine === 'bottom' &&
            (titleWraps
              ? titleGrows
                ? 'min-h-5 items-start'
                : 'h-10 items-start'
              : 'h-5'),
        )}
      >
        {items(lines.bottom)}
      </div>
    )

  const surfaceClassName = cn(
    'group/sidebar-row relative w-full cursor-pointer overflow-hidden rounded-md text-left font-inter outline-none select-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset',
    isActive
      ? 'bg-surface-selected hover:bg-surface-active forced-colors:outline-2 forced-colors:-outline-offset-2 forced-colors:outline-solid'
      : unsentDraft
        ? 'bg-warn/4 hover:bg-warn/8'
        : 'hover:bg-surface-hover',
    shouldRecede &&
      (status === 'preparing' || status === 'working') &&
      'opacity-70 transition-opacity focus-within:opacity-100 hover:opacity-100 motion-reduce:transition-none',
    isSelected &&
      'bg-primary/15 hover:bg-primary/20 forced-colors:outline-2 forced-colors:-outline-offset-2 forced-colors:outline-solid',
    isFileDragOver && 'ring-1 ring-ring ring-inset',
    isFileDragOver && !isActive && 'bg-surface-hover',
    variant === 'slim' && 'flex items-center gap-2.5 px-2.5',
    // The list says how far in a row stands (conversation-tree.css).
    variant === 'folder' &&
      'flex items-center gap-2.5 ps-(--thread-row-inset) pe-2.5',
    variant === 'folder-multiline' &&
      'flex flex-col justify-center py-1.5 ps-(--thread-row-inset) pe-2.5',
    (variant === 'slim' ||
      variant === 'folder' ||
      (variant === 'folder-multiline' && metaLine === null)) &&
      (touch ? 'h-11' : 'h-9'),
  )
  const projectIcon =
    project && shows('projectIcon') ? (
      <span
        className={cn(
          'flex shrink-0 transition-opacity',
          isSettled &&
            !isActive &&
            'opacity-40 grayscale group-focus-within/sidebar-row:opacity-100 group-focus-within/sidebar-row:grayscale-0 group-hover/sidebar-row:opacity-100 group-hover/sidebar-row:grayscale-0',
        )}
      >
        <ProjectDot color={project.color} />
      </span>
    ) : null

  // The pin sits after a leading project icon, where it sat before the line could be arranged, or
  // after the harness that stands in for one.
  const topTokens = (lines.top ?? []).filter((token) => token !== slotTime)
  const leadingTopTokens =
    topTokens[0]?.id === 'projectIcon' || topTokens.some(namesHarness) ? 1 : 0

  return (
    // The files' target is the whole place in the list, the gap to the next card included.
    <div className={cn(variant === 'card' && 'py-0.5')} {...files}>
      <ThreadHoverCardTrigger
        disabled={preview || controlsHeld}
        card={
          <SidebarThreadTooltip
            thread={thread}
            project={project}
            providerEntryByInstanceId={props.providerEntryByInstanceId}
            modelLabel={props.modelLabel}
            agentName={props.agentName}
            statusDetail={props.statusDetail}
            pullRequestList={props.pullRequestList}
          />
        }
        render={
          // biome-ignore lint/a11y/noStaticElementInteractions: a button by its role, but for a sample; a real <button> would nest those the row holds.
          <div
            {...surfaceProps}
            ref={props.surfaceRef}
            // A sample does nothing, so it is no button and no stop for Tab.
            role={preview ? undefined : 'button'}
            tabIndex={preview ? undefined : 0}
            data-row-variant={variant}
            data-selected={isSelected || undefined}
            aria-current={isActive ? 'page' : undefined}
            className={surfaceClassName}
            onClick={props.onThreadClick}
            onDoubleClick={handleDoubleClick}
            onKeyDown={handleKeyDown}
            onContextMenu={props.onContextMenu}
          />
        }
      >
        {variant === 'card' ? (
          <div
            className={cn(
              'px-2.5 py-2',
              titleGrows
                ? 'min-h-(--sidebar-card-height)'
                : 'h-(--sidebar-card-height)',
            )}
            style={
              {
                '--sidebar-card-height': `${(shape.height - CARD_GAP_PX) / 16}rem`,
              } as CSSProperties
            }
          >
            <div
              data-row-line="top"
              className={cn(
                'flex min-w-0 gap-1.5',
                titleWraps && titleLine === 'top'
                  ? 'h-10 items-start'
                  : 'h-5 items-center',
              )}
            >
              {/* It leads, so every card's status ends at the edge, and stands
 outside the clip, which would cut its touch target. */}
              {props.caret}
              {/* Clipped, so a crowded line cannot push the status slot and its hover controls out of
 the card. */}
              <div
                className={cn(
                  'flex min-w-0 flex-1 items-center gap-1.5 overflow-x-clip',
                  LINE_END_ROOM,
                )}
              >
                {draftIndicator}
                {items(topTokens.slice(0, leadingTopTokens))}
                {/* Left of the status slot, the pin would slide when hover swaps the
 label for the wider row controls. */}
                {pinIndicator}
                {items(topTokens.slice(leadingTopTokens))}
                {props.tag}
              </div>
              {statusSlot}
            </div>
            {lines.middle === null ? null : (
              <div
                data-row-line="middle"
                className={cn(
                  'mt-1 flex min-w-0 gap-1.5 overflow-x-clip',
                  LINE_END_ROOM,
                  titleWraps && titleLine === 'middle'
                    ? titleGrows
                      ? 'min-h-5 items-start'
                      : 'h-10 items-start'
                    : 'h-5 items-center',
                )}
              >
                {items(lines.middle)}
              </div>
            )}
            {metaLine}
          </div>
        ) : (
          <>
            {/* `contents` keeps one-line rows a single flex row. */}
            <div
              data-row-line="title"
              className={
                variant === 'folder-multiline'
                  ? 'flex h-6 min-w-0 items-center gap-2.5'
                  : 'contents'
              }
            >
              {/* Clipped, as on a card: the status slot keeps its room. */}
              <div
                className={
                  variant === 'folder-multiline'
                    ? 'flex min-w-0 flex-1 items-center gap-2.5 overflow-x-clip'
                    : 'contents'
                }
              >
                {variant === 'slim' ? projectIcon : null}
                {draftIndicator}
                {title}
                {variant === 'folder-multiline' && lines.middle
                  ? items(lines.middle)
                  : null}
                {pinIndicator}
                {props.tag}
              </div>
              {variant === 'folder-multiline' || !shows('terminals')
                ? null
                : props.terminals}
              {variant === 'folder-multiline' || !shows('issues')
                ? null
                : props.issueBadge}
              {/* A finger finds ⋯ at the edge of every row. With a pointer the
 caret closes the row: hover's wider controls would push it. */}
              {touch ? props.caret : null}
              {statusSlot}
              {touch ? null : props.caret}
            </div>
            {variant === 'folder-multiline' ? metaLine : null}
          </>
        )}
      </ThreadHoverCardTrigger>
    </div>
  )
}
