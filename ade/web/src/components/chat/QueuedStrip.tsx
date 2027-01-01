// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import {
  ArrowUp,
  ChevronDown,
  ChevronUp,
  GripVertical,
  Pencil,
  X,
} from '@iii-workers/icons'
import { type DragEvent, type PointerEvent, useId, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Kbd, KbdGroup } from '@/components/shadcn/kbd'
import { IconButton } from '@/components/ui/IconButton'
import { formatBinding } from '@/lib/keybindings/bindings'
import { bindingsFor, hoverTitle } from '@/lib/keybindings/registry'
import { Markdown } from '@/lib/markdown'
import { cn } from '@/lib/utils'
import type { Attachment } from '@/types/chat'
import { ATTACHMENTS_ONLY } from './held-queue'
import { SteerLabel } from './steer-mark'

export interface QueuedStripRow {
  id: string
  text: string
  /** Its files, by name; known for what this tab queued. */
  attachments?: readonly Attachment[]
  /** Paused: the harness holds it since a restart or a Stop. */
  held?: boolean
  /** The agent did not say whether it took it. */
  unconfirmed?: boolean
  /** It is open in the message box. */
  editing?: boolean
  /** The running turn reads it, between two steps. */
  joins?: boolean
  /** What its own turn runs on, as the model picker writes it. */
  model?: string
}

export interface QueuedStripProps {
  rows: QueuedStripRow[]
  /** The harness is delivering the rows now: no edits, they read Delivering. */
  draining: boolean
  /** Whether a row can be loaded into the composer (this tab's own drafts). */
  canEdit: (id: string) => boolean
  /** Whether a row can be taken out of the queue. */
  canRemove: (id: string) => boolean
  /** Whether a row can change places. */
  canMove: (id: string) => boolean
  /** Whether a row can be sent at once. */
  canSendNow?: (id: string) => boolean
  onSendNow?: (id: string) => void
  onEdit: (id: string) => void
  /** Give up the edit of the row that is `editing`. */
  onCancelEdit?: () => void
  onRemove: (id: string) => void
  /** Put `id` just before `beforeId`, or last with `null`. */
  onMove: (id: string, beforeId: string | null) => void
  /** Send the paused rows; absent when the composer's Resume does. */
  onResume?: () => void
  resuming?: boolean
}

/** A click leaves the caret in the message box, also when the button goes away
 *  with its message; the keyboard still works. */
const keepCaret = (event: PointerEvent) => event.preventDefault()

/** A longer queue shows its first messages and a button that shows the rest. */
const VISIBLE_ROWS = 3

/**
 * The messages that wait for the agent, at the end of the chat, where they
 * will stand once sent: each reads like a sent one but dashed and unfilled,
 * with its actions under it.
 */
export function QueuedStrip({
  rows,
  draining,
  canEdit,
  canRemove,
  canMove,
  canSendNow,
  onSendNow,
  onEdit,
  onCancelEdit,
  onRemove,
  onMove,
  onResume,
  resuming = false,
}: QueuedStripProps) {
  const listId = useId()
  const [showAll, setShowAll] = useState(false)
  const [dragging, setDragging] = useState<string | null>(null)
  // Where the dragged row would land: before this row id, or last (`null`).
  const [dropBefore, setDropBefore] = useState<string | null | undefined>(
    undefined,
  )

  const long = rows.length > VISIBLE_ROWS
  // The one open in the message box keeps its Cancel in sight.
  const visible =
    long && !showAll
      ? rows.filter((row, index) => index < VISIBLE_ROWS - 1 || row.editing)
      : rows
  // One that is being edited is held as well, but goes on by itself.
  const paused = rows.filter((row) => row.held && !row.editing).length

  const lastVisible = rows.indexOf(visible[visible.length - 1])
  const behindVisible = rows[lastVisible + 1]?.id ?? null

  const endDrag = () => {
    setDragging(null)
    setDropBefore(undefined)
  }

  // Before the first one whose middle is below the pointer, also from the gap
  // between two; else behind the last that shows.
  const dragOver = (event: DragEvent<HTMLOListElement>) => {
    if (!dragging) return
    event.preventDefault()
    event.dataTransfer.dropEffect = 'move'
    const items = [...event.currentTarget.children]
    const below = items.findIndex((item) => {
      const box = item.getBoundingClientRect()
      return event.clientY < box.top + box.height / 2
    })
    const before = below < 0 ? behindVisible : visible[below].id
    if (dropBefore !== before) setDropBefore(before)
  }

  const commitDrop = () => {
    if (dragging && dropBefore !== undefined) {
      const from = rows.findIndex((row) => row.id === dragging)
      const next = rows[from + 1]?.id ?? null
      // Dropped where it already is: before itself, or before its successor.
      if (dropBefore !== dragging && dropBefore !== next) {
        onMove(dragging, dropBefore)
      }
    }
    endDrag()
  }

  return (
    <section
      className="relative flex flex-col gap-2 font-inter"
      aria-label="queued messages"
    >
      <span className="sr-only" aria-live="polite">
        {rows.length} queued
      </span>
      <ol
        id={listId}
        className="flex flex-col items-end gap-3"
        onDragOver={dragOver}
        onDrop={(event) => {
          event.preventDefault()
          commitDrop()
        }}
      >
        {visible.map((row, position) => {
          const index = rows.indexOf(row)
          const delivering = draining && !row.held
          const movable =
            rows.length > 1 && !delivering && !row.editing && canMove(row.id)
          const files = row.attachments ?? []
          const first = index === 0
          const last = index === rows.length - 1
          return (
            <li
              key={row.id}
              aria-label={`Queued message ${index + 1} of ${rows.length}, not sent`}
              aria-posinset={index + 1}
              aria-setsize={rows.length}
              aria-current={row.editing ? 'true' : undefined}
              data-dragging={dragging === row.id || undefined}
              data-drop={
                dragging === null
                  ? undefined
                  : dropBefore === row.id
                    ? 'before'
                    : position === visible.length - 1 &&
                        dropBefore === behindVisible
                      ? 'after'
                      : undefined
              }
              className="chat-queued group/queued relative flex w-full flex-col items-end gap-1"
            >
              {row.joins && !rows[index - 1]?.joins ? (
                <SteerLabel state="waiting" />
              ) : null}
              <div className="chat-user-bubble-wrap">
                <div
                  data-queued-bubble=""
                  className="chat-user-bubble chat-prose break-words border border-dashed"
                >
                  {files.length > 0 ? (
                    <span className="flex flex-wrap gap-x-2 text-xs">
                      {files.map((file) => (
                        <span key={file.id} className="truncate">
                          {file.name}
                        </span>
                      ))}
                    </span>
                  ) : null}
                  {/* In full, like a sent one: it is read before it is sent. */}
                  {row.text.trim() &&
                  !(files.length > 0 && row.text === ATTACHMENTS_ONLY) ? (
                    <Markdown>{row.text}</Markdown>
                  ) : null}
                </div>
              </div>
              <div className="flex min-h-7 items-center gap-0.5 text-ink-faint text-xs">
                {/* Taken away in the middle of a drag, the end of it is not heard. */}
                {movable || dragging === row.id ? (
                  <span className="flex items-center opacity-0 transition-opacity duration-(--motion-duration-control) pointer-coarse:opacity-100 focus-within:opacity-100 group-hover/queued:opacity-100">
                    {/* biome-ignore lint/a11y/noStaticElementInteractions: a pointer's shortcut for the two buttons beside it */}
                    <span
                      draggable
                      data-queued-grip=""
                      title="Drag to reorder"
                      className="flex size-7 cursor-grab items-center justify-center active:cursor-grabbing pointer-coarse:hidden"
                      onDragStart={(event) => {
                        event.dataTransfer.effectAllowed = 'move'
                        event.dataTransfer.setData('text/plain', row.text)
                        const item = event.currentTarget.closest('li')
                        const box = item?.getBoundingClientRect()
                        if (item && box) {
                          event.dataTransfer.setDragImage(
                            item,
                            event.clientX - box.left,
                            event.clientY - box.top,
                          )
                        }
                        setDragging(row.id)
                      }}
                      onDragEnd={endDrag}
                    >
                      <GripVertical aria-hidden className="size-4" />
                    </span>
                    <IconButton
                      label="Move up"
                      size="sm"
                      tooltipSide="top"
                      disabled={first}
                      onClick={() => onMove(row.id, rows[index - 1].id)}
                    >
                      <ChevronUp aria-hidden className="size-4" />
                    </IconButton>
                    <IconButton
                      label="Move down"
                      size="sm"
                      tooltipSide="top"
                      disabled={last}
                      onClick={() => {
                        // It would go out of sight.
                        if (long && position === visible.length - 1) {
                          setShowAll(true)
                        }
                        onMove(row.id, rows[index + 2]?.id ?? null)
                      }}
                    >
                      <ChevronDown aria-hidden className="size-4" />
                    </IconButton>
                  </span>
                ) : null}
                {row.model ? (
                  <span
                    data-queued-model=""
                    title={row.model}
                    className="max-w-48 truncate px-1"
                  >
                    <span className="sr-only">Runs on </span>
                    {row.model}
                  </span>
                ) : null}
                {row.held && !row.editing ? (
                  <span className="px-1">
                    {row.unconfirmed ? 'The agent may have it' : 'Paused'}
                  </span>
                ) : null}
                {row.editing ? (
                  <>
                    <span className="px-1 text-ink">
                      Editing in the message box
                    </span>
                    <Button variant="ghost" size="sm" onClick={onCancelEdit}>
                      Cancel
                    </Button>
                  </>
                ) : delivering ? (
                  <span className="px-1">Delivering</span>
                ) : (
                  <>
                    {canSendNow?.(row.id) ? (
                      <Button
                        variant="ghost"
                        size="sm"
                        onPointerDown={keepCaret}
                        onClick={() => onSendNow?.(row.id)}
                      >
                        <ArrowUp aria-hidden className="size-4" />
                        Send now
                        {first && !row.unconfirmed ? (
                          <KbdGroup
                            aria-hidden
                            className="pointer-coarse:hidden"
                          >
                            {formatBinding(
                              bindingsFor('queue.sendFirst')[0],
                            ).map((key) => (
                              <Kbd key={key}>{key}</Kbd>
                            ))}
                          </KbdGroup>
                        ) : null}
                      </Button>
                    ) : movable && !first ? (
                      <IconButton
                        label="Send next"
                        size="sm"
                        tooltipSide="top"
                        onClick={() => onMove(row.id, rows[0].id)}
                      >
                        <ArrowUp aria-hidden className="size-4" />
                      </IconButton>
                    ) : null}
                    <IconButton
                      label="Edit"
                      tooltip={
                        last
                          ? hoverTitle(
                              'Edit in the message box',
                              'queue.editLatest',
                            )
                          : 'Edit in the message box'
                      }
                      size="sm"
                      tooltipSide="top"
                      disabled={!canEdit(row.id)}
                      onClick={() => onEdit(row.id)}
                    >
                      <Pencil aria-hidden className="size-4" />
                    </IconButton>
                    <IconButton
                      label="Remove from queue"
                      size="sm"
                      tooltipSide="top"
                      disabled={!canRemove(row.id)}
                      onPointerDown={keepCaret}
                      onClick={() => onRemove(row.id)}
                    >
                      <X aria-hidden className="size-4" />
                    </IconButton>
                  </>
                )}
              </div>
            </li>
          )
        })}
      </ol>
      {long || (paused > 0 && onResume) ? (
        <div className="flex items-center gap-1 self-end">
          {long ? (
            <Button
              variant="ghost"
              size="sm"
              aria-expanded={showAll}
              aria-controls={listId}
              onPointerDown={keepCaret}
              onClick={() => setShowAll((value) => !value)}
            >
              {showAll ? 'Show fewer' : `Show all ${rows.length} queued`}
              <ChevronDown
                aria-hidden
                className={cn('size-4', showAll && 'rotate-180')}
              />
            </Button>
          ) : null}
          {paused > 0 && onResume ? (
            <Button
              variant="ghost"
              size="sm"
              disabled={resuming}
              onClick={onResume}
            >
              Resume
            </Button>
          ) : null}
        </div>
      ) : null}
    </section>
  )
}
