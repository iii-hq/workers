import {
  ArrowUp,
  ChevronDown,
  ChevronUp,
  GripVertical,
  Pencil,
  X,
} from '@iii-workers/icons'
import { type DragEvent, useId, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Kbd, KbdGroup } from '@/components/shadcn/kbd'
import { IconButton } from '@/components/ui/IconButton'
import { formatBinding } from '@/lib/keybindings/bindings'
import { bindingsFor, hoverTitle } from '@/lib/keybindings/registry'
import { Markdown } from '@/lib/markdown'
import { cn } from '@/lib/utils'
import type { Attachment } from '@/types/chat'

// viewport: phone chrome — the reordering and the times a pointer hovers for
// are always there on a phone.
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

  const endDrag = () => {
    setDragging(null)
    setDropBefore(undefined)
  }

  // Over a row: its top half lands the dragged row before it, its bottom
  // half before the next one (or last).
  const dragOver = (event: DragEvent<HTMLLIElement>, id: string) => {
    if (!dragging) return
    event.preventDefault()
    event.dataTransfer.dropEffect = 'move'
    const box = event.currentTarget.getBoundingClientRect()
    const lower = event.clientY > box.top + box.height / 2
    const index = rows.findIndex((row) => row.id === id)
    const before = lower ? (rows[index + 1]?.id ?? null) : id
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
      className="chat-queue flex flex-col gap-2 font-inter"
      aria-label="queued messages"
    >
      <span className="sr-only" aria-live="polite">
        {rows.length} queued
      </span>
      <ol id={listId} className="flex flex-col items-end gap-3">
        {visible.map((row) => {
          const index = rows.indexOf(row)
          const delivering = draining && !row.held
          const movable =
            rows.length > 1 && !delivering && !row.editing && canMove(row.id)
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
                    : last && dropBefore === null
                      ? 'after'
                      : undefined
              }
              onDragOver={(event) => dragOver(event, row.id)}
              onDrop={(event) => {
                event.preventDefault()
                commitDrop()
              }}
              className="chat-queued group/queued relative flex w-full flex-col items-end gap-1"
            >
              <div
                data-queued-bubble=""
                className={cn(
                  'chat-user-bubble chat-prose min-w-0 max-w-[80%] break-words border border-dashed',
                  row.editing
                    ? 'border-primary/60 text-ink'
                    : 'border-muted-foreground/40 text-ink-faint',
                )}
              >
                {row.attachments?.length ? (
                  <span className="flex flex-wrap gap-x-2 text-xs">
                    {row.attachments.map((file) => (
                      <span key={file.id} className="truncate">
                        {file.name}
                      </span>
                    ))}
                  </span>
                ) : null}
                {/* In full, like a sent one: it is read before it is sent. */}
                {row.text.trim() ? <Markdown>{row.text}</Markdown> : null}
              </div>
              <div className="flex min-h-7 items-center gap-0.5 text-ink-faint text-xs">
                {movable ? (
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
                        if (item) event.dataTransfer.setDragImage(item, 0, 0)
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
                        setShowAll(true)
                        onMove(row.id, rows[index + 2]?.id ?? null)
                      }}
                    >
                      <ChevronDown aria-hidden className="size-4" />
                    </IconButton>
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
                        onClick={() => onSendNow?.(row.id)}
                      >
                        <ArrowUp aria-hidden className="size-4" />
                        Send now
                        {first ? (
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
              // The message box keeps the caret; the keyboard still works.
              onPointerDown={(event) => event.preventDefault()}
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
