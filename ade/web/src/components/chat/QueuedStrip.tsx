import { ArrowUp, ChevronDown, Clock, PenLine, X } from '@iii-workers/icons'
import { type CSSProperties, useState } from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { Kbd } from '@/components/ui/Kbd'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import { arrangedAround, movedBefore } from './queue-order'
import { ReorderHandle } from './ReorderHandle'

export interface QueuedStripRow {
  id: string
  text: string
}

export interface QueuedStripProps {
  rows: QueuedStripRow[]
  /** The harness is delivering the rows now: no edits, they read Delivering. */
  draining: boolean
  /** The queued message in the composer now: shown last, where it goes back. */
  editing?: string | null
  /** Whether a row can be loaded into the composer (this tab's own drafts). */
  canEdit: (id: string) => boolean
  /** Whether a row can be taken out of the queue. */
  canRemove: (id: string) => boolean
  /** Whether a row can change places (drag, send next). */
  canMove: (id: string) => boolean
  onEdit: (id: string) => void
  onRemove: (id: string) => void
  /** Put `id` just before `beforeId`, or last with `null`. */
  onMove: (id: string, beforeId: string | null) => void
  /** The keyboard line under the rows; `null` shows none. */
  hint: 'browse' | 'editing' | null
}

/** Under a finger a row's actions always show; a pointer finds them on it. */
const actionsClass = 'flex shrink-0 items-center'
const onHoverClass =
  'pointer-fine:w-0 pointer-fine:overflow-hidden pointer-fine:group-focus-within/queued:w-auto pointer-fine:group-hover/queued:w-auto'
const actionClass = 'size-control-lg pointer-coarse:size-control-touch'

/**
 * The messages waiting for the running turn, as a card above the field. One is
 * a single line; from two on, a header folds the list and each row has its
 * grip (drag it, or the arrow keys). A tap on a row edits it.
 */
export function QueuedStrip({
  rows,
  draining,
  editing = null,
  canEdit,
  canRemove,
  canMove,
  onEdit,
  onRemove,
  onMove,
  hint,
}: QueuedStripProps) {
  const [collapsed, setCollapsed] = useState(false)
  // The row in the hand, and the order it has put the list in: the queue
  // itself moves once, when it lets go.
  const [held, setHeld] = useState<{
    id: string
    order: readonly string[]
  } | null>(null)
  const ids = rows.map((row) => row.id)
  const order =
    held && ids.every((id) => held.order.includes(id)) ? held.order : ids
  const count = rows.length + (editing === null ? 0 : 1)
  const single = count === 1

  const commit = (id: string, next: readonly string[]) => {
    const before = movedBefore(ids, next, id)
    if (before !== undefined) onMove(id, before)
  }

  const row = (item: QueuedStripRow) => {
    const place = order.indexOf(item.id)
    const first = place === 0
    const movable = !draining && canMove(item.id)
    const editable = !draining && canEdit(item.id)
    const inHand = held?.id === item.id
    const words = (
      <>
        <span className={cn(textClass, 'text-ink')}>{item.text}</span>
        {draining ? (
          <Note>Delivering</Note>
        ) : first && !single ? (
          <Note>Goes next</Note>
        ) : (
          <Note className="pointer-fine:hidden">
            {editable ? 'Queued · Tap to edit' : 'Queued'}
          </Note>
        )}
      </>
    )
    return (
      <li
        key={item.id}
        data-reorder-item={item.id}
        data-held={inHand || undefined}
        style={{ '--place': place } as CSSProperties}
        className={cn(
          'group/queued order-(--place) flex min-h-10 items-center pr-0.5 pointer-coarse:min-h-13.5',
          !single && 'border-t border-edge',
          inHand &&
            'm-1.5 rounded-lg border border-input bg-muted shadow-floating',
        )}
      >
        {single ? (
          <Clock aria-hidden className={leadClass} />
        ) : movable ? (
          <ReorderHandle
            label={item.text.slice(0, 80)}
            onGrab={() => setHeld({ id: item.id, order })}
            onMove={(target) => {
              const next = arrangedAround(order, item.id, target)
              if (held) setHeld({ id: item.id, order: next })
              else commit(item.id, next)
            }}
            onRelease={() => {
              if (held) commit(item.id, held.order)
              setHeld(null)
            }}
            className={gripClass}
          />
        ) : (
          <span aria-hidden className={gripClass} />
        )}
        {editable ? (
          <Pressable
            title="Edit"
            onClick={() => onEdit(item.id)}
            className={cn(wordsClass, 'rounded-md')}
          >
            {words}
          </Pressable>
        ) : (
          <span className={wordsClass}>{words}</span>
        )}
        {draining || inHand ? null : (
          <span className={cn(actionsClass, !single && onHoverClass)}>
            {first ? null : (
              <IconButton
                label="Send next"
                tooltipSide="top"
                className={actionClass}
                disabled={!movable}
                onClick={() => onMove(item.id, order[0])}
              >
                <ArrowUp aria-hidden className="size-4" />
              </IconButton>
            )}
            {editable ? (
              <IconButton
                label="Edit"
                tooltipSide="top"
                className={cn(actionClass, 'pointer-coarse:hidden')}
                onClick={() => onEdit(item.id)}
              >
                <PenLine aria-hidden className="size-4" />
              </IconButton>
            ) : null}
            <IconButton
              label="Remove from queue"
              tooltipSide="top"
              className={actionClass}
              disabled={!canRemove(item.id)}
              onClick={() => onRemove(item.id)}
            >
              <X aria-hidden className="size-4" />
            </IconButton>
          </span>
        )}
      </li>
    )
  }

  return (
    <section
      className="mb-2 font-inter text-sm pointer-coarse:text-base"
      aria-label="queued messages"
      data-composer-queue=""
    >
      <div className="overflow-hidden rounded-lg border border-edge bg-card">
        {single ? null : (
          <Pressable
            aria-expanded={!collapsed}
            aria-label={
              collapsed ? 'Show queued messages' : 'Hide queued messages'
            }
            onClick={() => setCollapsed((value) => !value)}
            className="flex h-10 w-full items-center gap-2.25 pr-3.5 pl-2.5 text-left text-sm font-medium text-ink focus-visible:ring-inset pointer-coarse:h-control-touch"
          >
            <Clock aria-hidden className="size-4 shrink-0 text-ink-faint" />
            Queued messages
            <span className="flex-1 font-mono text-body font-normal text-ink-faint">
              {count}
            </span>
            <ChevronDown
              aria-hidden
              className={cn(
                'size-4 shrink-0 text-ink-faint transition-transform duration-(--motion-duration-control) ease-(--motion-ease-standard)',
                collapsed && 'rotate-180',
              )}
            />
          </Pressable>
        )}
        {collapsed && !single ? null : (
          <ul
            data-reorder-list=""
            className="flex max-h-[min(13.75rem,calc(var(--visible-height,100dvh)*0.25))] flex-col overflow-y-auto overscroll-y-contain"
          >
            {rows.map(row)}
            {editing === null ? null : (
              <li
                data-queued-editing=""
                className={cn(
                  'order-last flex min-h-10 items-center pr-0.5 pointer-coarse:min-h-13.5 pointer-coarse:pr-3.5',
                  !single && 'border-t border-edge',
                )}
              >
                <PenLine aria-hidden className={leadClass} />
                <span className={cn(wordsClass, 'text-ink-faint')}>
                  <span className={textClass}>{editing}</span>
                  <Note>Editing below</Note>
                </span>
              </li>
            )}
          </ul>
        )}
      </div>
      {hint && !(collapsed && !single) ? (
        <p className="flex items-center gap-1.5 px-1 pt-2 text-body text-ink-faint pointer-coarse:hidden">
          {hint === 'editing' ? (
            <>
              <Kbd>↑</Kbd>
              <Kbd>↓</Kbd>
              <span>to cycle · Enter saves · Enter on nothing removes</span>
            </>
          ) : (
            <>
              <Kbd>↑</Kbd>
              <span>to edit queued messages</span>
            </>
          )}
        </p>
      ) : null}
    </section>
  )
}

const gripClass = 'w-9 shrink-0 pointer-coarse:w-control-touch'
const leadClass =
  'mr-2.75 ml-2.5 size-4 shrink-0 text-ink-faint pointer-coarse:mr-4.5'
const textClass = 'min-w-0 truncate pointer-fine:flex-1 pointer-coarse:w-full'
const wordsClass =
  'flex h-9 min-w-0 flex-1 items-center gap-2.5 pr-1 text-left pointer-coarse:h-13 pointer-coarse:flex-col pointer-coarse:items-start pointer-coarse:justify-center pointer-coarse:gap-0'

function Note({
  className,
  children,
}: {
  className?: string
  children: string
}) {
  return (
    <span
      className={cn(
        'shrink-0 text-body text-ink-faint pointer-fine:pr-2.5 pointer-coarse:text-xs',
        className,
      )}
    >
      {children}
    </span>
  )
}
