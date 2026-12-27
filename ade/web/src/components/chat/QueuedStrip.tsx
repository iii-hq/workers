import {
  ArrowUp,
  ChevronDown,
  GripVertical,
  ListOrdered,
  Pencil,
  X,
} from '@iii-workers/icons'
import { type DragEvent, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import { Kbd } from '@/components/ui/Kbd'
import { cn } from '@/lib/utils'

// viewport: phone chrome — 16px rows on a phone, 14px above it, and the
// keyboard hint hidden where there is no keyboard.
export interface QueuedStripRow {
  id: string
  text: string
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
  /** Whether a row can change places (drag, send next). */
  canMove: (id: string) => boolean
  /** Whether a row can be sent at once; absent with a harness that can't. */
  canSendNow?: (id: string) => boolean
  onSendNow?: (id: string) => void
  onEdit: (id: string) => void
  /** Give up the edit of the row that is `editing`. */
  onCancelEdit?: () => void
  onRemove: (id: string) => void
  /** Put `id` just before `beforeId`, or last with `null`. */
  onMove: (id: string, beforeId: string | null) => void
  /** The keyboard line under the rows; `null` shows none. */
  hint: 'browse' | 'editing' | null
  /** Send what is paused; absent where nobody may. */
  onResume?: () => void
  /** Resume was pressed and is not answered yet. */
  resuming?: boolean
}

/**
 * The messages waiting for the running turn, as the top of the composer's
 * stack: one outlined surface that runs on into the folder tray under it. A
 * header with the count and a collapse toggle; one row per message with its
 * grip (drag to reorder) and its actions — send now or next, edit, remove —
 * always shown; then the ↑ hint.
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
  hint,
  onResume,
  resuming = false,
}: QueuedStripProps) {
  const [collapsed, setCollapsed] = useState(false)
  const [dragging, setDragging] = useState<string | null>(null)
  // Where the dragged row would land: before this row id, or last (`null`).
  const [dropBefore, setDropBefore] = useState<string | null | undefined>(
    undefined,
  )

  // One that is being edited is held as well, but goes on by itself.
  const paused = rows.filter((row) => row.held && !row.editing).length

  const endDrag = () => {
    setDragging(null)
    setDropBefore(undefined)
  }

  // Over a row: its top half lands the dragged row before it, its bottom
  // half before the next one (or last).
  const dragOver = (event: DragEvent<HTMLLIElement>, index: number) => {
    if (!dragging) return
    event.preventDefault()
    event.dataTransfer.dropEffect = 'move'
    const box = event.currentTarget.getBoundingClientRect()
    const lower = event.clientY > box.top + box.height / 2
    const before = lower ? (rows[index + 1]?.id ?? null) : rows[index].id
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
      className="composer-queue-layer font-inter"
      aria-label="queued messages"
    >
      <div className="flex h-11 items-center gap-2 pr-1.5 pl-3">
        <ListOrdered aria-hidden className="size-4 shrink-0 text-ink-faint" />
        <span className="min-w-0 truncate text-sm text-ink">
          Queued messages
        </span>
        <span className="text-sm text-ink-faint tabular-nums">
          {rows.length}
        </span>
        {paused > 0 ? (
          <span className="shrink-0 text-sm text-ink-faint">
            {paused === rows.length ? 'Paused' : `${paused} paused`}
          </span>
        ) : null}
        <span className="ml-auto flex shrink-0 items-center gap-1">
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
          <IconButton
            label={collapsed ? 'Show queued messages' : 'Hide queued messages'}
            size="sm"
            tooltipSide="top"
            onClick={() => setCollapsed((value) => !value)}
          >
            <ChevronDown
              aria-hidden
              className={cn(
                'size-4 transition-transform duration-(--motion-duration-control) ease-(--motion-ease-standard)',
                !collapsed && 'rotate-180',
              )}
            />
          </IconButton>
        </span>
      </div>
      {collapsed ? null : (
        <>
          <ul className="flex flex-col gap-0.5 border-t border-edge py-1">
            {rows.map((row, index) => {
              const delivering = draining && !row.held
              const movable = !delivering && !row.editing && canMove(row.id)
              const first = index === 0
              const last = index === rows.length - 1
              return (
                <li
                  key={row.id}
                  draggable={movable}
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
                  onDragStart={(event) => {
                    event.dataTransfer.effectAllowed = 'move'
                    event.dataTransfer.setData('text/plain', row.text)
                    setDragging(row.id)
                  }}
                  onDragOver={(event) => dragOver(event, index)}
                  onDrop={(event) => {
                    event.preventDefault()
                    commitDrop()
                  }}
                  onDragEnd={endDrag}
                  className="composer-queue-row group/queued relative mx-1 flex min-h-10 items-center gap-2 rounded-md pr-1 pl-1 hover:bg-foreground/5"
                >
                  <span
                    aria-hidden
                    className={cn(
                      'flex size-6 shrink-0 items-center justify-center text-ink-faint',
                      movable
                        ? 'cursor-grab active:cursor-grabbing'
                        : 'opacity-40',
                    )}
                  >
                    <GripVertical className="size-4" />
                  </span>
                  <span className="min-w-0 flex-1 truncate text-base text-ink sm:text-sm">
                    {row.text}
                  </span>
                  {row.unconfirmed ? (
                    <span className="shrink-0 text-ink-faint text-xs">
                      The agent may have it
                    </span>
                  ) : null}
                  {row.editing ? (
                    <>
                      <span className="shrink-0 text-ink-faint text-xs">
                        Editing in the message box
                      </span>
                      <Button variant="ghost" size="sm" onClick={onCancelEdit}>
                        Cancel
                      </Button>
                    </>
                  ) : delivering ? (
                    <span className="shrink-0 pr-1.5 text-xs text-ink-faint">
                      Delivering
                    </span>
                  ) : (
                    <span className="flex shrink-0 items-center">
                      {canSendNow?.(row.id) ? (
                        <Button
                          variant="ghost"
                          size="sm"
                          onClick={() => onSendNow?.(row.id)}
                        >
                          <ArrowUp aria-hidden className="size-4" />
                          Send now
                        </Button>
                      ) : (
                        <IconButton
                          label={first ? 'Goes next' : 'Send next'}
                          size="sm"
                          tooltipSide="top"
                          disabled={first || !movable}
                          onClick={() => onMove(row.id, rows[0].id)}
                        >
                          <ArrowUp aria-hidden className="size-4" />
                        </IconButton>
                      )}
                      <IconButton
                        label="Edit"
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
                    </span>
                  )}
                </li>
              )
            })}
          </ul>
          {hint ? (
            <div className="flex min-h-10 items-center gap-1.5 px-3 text-xs text-ink-faint max-sm:hidden">
              {hint === 'editing' ? (
                <>
                  <Kbd>↑</Kbd>
                  <Kbd>↓</Kbd>
                  <span>
                    to cycle · Enter sends the edit · empty Enter removes
                  </span>
                </>
              ) : (
                <>
                  <Kbd>↑</Kbd>
                  <span>to edit queued messages</span>
                </>
              )}
            </div>
          ) : null}
        </>
      )}
    </section>
  )
}
