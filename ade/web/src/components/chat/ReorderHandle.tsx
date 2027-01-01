import { GripVertical } from '@iii-workers/icons'
import { type KeyboardEvent, type PointerEvent, useRef } from 'react'
import { Button } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'

export type ReorderTarget = { before: string } | { after: string }

/** The items of the handle's list, top to bottom: `[data-reorder-item]` children. */
function listItems(handle: Element): HTMLElement[] {
  const list = handle.closest('[data-reorder-list]')
  if (!list) return []
  const top = (item: HTMLElement) => item.getBoundingClientRect().top
  return [...list.querySelectorAll<HTMLElement>(':scope > [data-reorder-item]')]
    .filter((item) => !item.hidden)
    .sort((a, b) => top(a) - top(b))
}

const idOf = (item: HTMLElement) => item.dataset.reorderItem ?? ''

/**
 * The grip that moves an item of the closest `[data-reorder-list]`: drag it
 * (mouse or touch; the list reorders as it goes) or use the arrow keys,
 * Home and End. It names its target by a neighbour on screen, so items
 * that are not shown keep their places.
 */
export function ReorderHandle({
  label,
  onMove,
  onGrab,
  onRelease,
  className,
}: {
  /** The item's name, for "Move <label>". */
  label: string
  onMove: (target: ReorderTarget) => void
  /** A drag starts and ends: for a list that moves once, when it is let go. */
  onGrab?: () => void
  onRelease?: () => void
  className?: string
}) {
  const ref = useRef<HTMLButtonElement>(null)
  const dragging = useRef(false)

  const move = (target: ReorderTarget) => {
    onMove(target)
    // A reorder can take the focused node out of the DOM for a moment.
    requestAnimationFrame(() => ref.current?.focus({ preventScroll: true }))
  }

  const onPointerDown = (event: PointerEvent<HTMLButtonElement>) => {
    if (event.button !== 0) return
    event.preventDefault()
    event.currentTarget.setPointerCapture(event.pointerId)
    dragging.current = true
    event.currentTarget
      .closest('[data-reorder-item]')
      ?.setAttribute('data-dragging', '')
    onGrab?.()
  }

  const onPointerMove = (event: PointerEvent<HTMLButtonElement>) => {
    if (!dragging.current) return
    const mine = event.currentTarget.closest<HTMLElement>('[data-reorder-item]')
    if (!mine) return
    const items = listItems(event.currentTarget)
    const others = items.filter((item) => item !== mine)
    const above = others.filter((item) => {
      const rect = item.getBoundingClientRect()
      return rect.top + rect.height / 2 < event.clientY
    })
    if (items.indexOf(mine) === above.length) return
    const last = above.at(-1)
    if (last) onMove({ after: idOf(last) })
    else if (others[0]) onMove({ before: idOf(others[0]) })
  }

  const onPointerEnd = (event: PointerEvent<HTMLButtonElement>) => {
    if (!dragging.current) return
    dragging.current = false
    onRelease?.()
    event.currentTarget
      .closest('[data-reorder-item]')
      ?.removeAttribute('data-dragging')
  }

  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    const mine = event.currentTarget.closest<HTMLElement>('[data-reorder-item]')
    if (!mine) return
    const items = listItems(event.currentTarget)
    const at = items.indexOf(mine)
    const first = items[0]
    const last = items.at(-1)
    let target: ReorderTarget | null = null
    if (event.key === 'ArrowUp' && at > 0) {
      target = { before: idOf(items[at - 1]) }
    } else if (event.key === 'ArrowDown' && at < items.length - 1) {
      target = { after: idOf(items[at + 1]) }
    } else if (event.key === 'Home' && first && first !== mine) {
      target = { before: idOf(first) }
    } else if (event.key === 'End' && last && last !== mine) {
      target = { after: idOf(last) }
    }
    if (!target) return
    event.preventDefault()
    move(target)
  }

  return (
    <Button
      ref={ref}
      type="button"
      variant="quiet"
      size="icon-sm"
      aria-label={`Move ${label}`}
      title="Drag, or use the arrow keys"
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerEnd}
      onPointerCancel={onPointerEnd}
      onKeyDown={onKeyDown}
      className={cn('cursor-grab touch-none active:cursor-grabbing', className)}
    >
      <GripVertical aria-hidden className="size-4" />
    </Button>
  )
}
