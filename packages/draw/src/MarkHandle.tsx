/**
 * What of a mark takes the pointer and the keys: its number, a text's own
 * words, or the lines of a mark that wears no number. A real button: Enter
 * opens or selects it, the arrows move it, Delete removes it.
 */

import { type CSSProperties, type MouseEvent, type PointerEvent, useEffect, useMemo, useRef } from 'react'
import { cn } from './cn'
import { type Mark, type MarkKind, markKind, movedMark, outlinePath, placeWords, type Size } from './marks'
import type { Point } from './stroke'
import { boxOf } from './text'

const KIND_NAMES: Record<MarkKind, string> = {
  pin: 'pin',
  rect: 'box',
  arrow: 'arrow',
  draw: 'freehand line',
  text: 'text',
}

const NUDGE = 0.005
const NUDGES: Readonly<Record<string, readonly [number, number]>> = {
  ArrowLeft: [-NUDGE, 0],
  ArrowRight: [NUDGE, 0],
  ArrowUp: [0, -NUDGE],
  ArrowDown: [0, NUDGE],
}
/** A pointer that moved less than this is a click. */
const DRAG_FROM = 3
/** How far from its line a mark is taken: every nearer grip lies above all the
 * farther ones (styles.css), so of two lines the nearer one is meant. */
const GRIPS = ['far', 'near', 'on'] as const

interface MarkHandleProps {
  mark: Mark
  view: Size
  /** Null for a text, and for a mark that wears none. */
  number: number | null
  open: boolean
  /** Whether a pointer can take it now; the keys always can. */
  takesPointer: boolean
  placeOf(at: { clientX: number; clientY: number }): Point | null
  onOpen(): void
  /** It is being dragged from now on. */
  onDrag(): void
  /** It has the keys. */
  onFocus(): void
  onMove(dx: number, dy: number): void
  onRemove(): void
}

export function MarkHandle({
  mark,
  view,
  number,
  open,
  takesPointer,
  placeOf,
  onOpen,
  onDrag,
  onFocus,
  onMove,
  onRemove,
}: MarkHandleProps) {
  // `from` is the mark as the drag found it: the place follows the pointer from
  // there, so a pointer that comes back from outside meets its mark again.
  const dragRef = useRef<{ x: number; y: number; at: Point; from: Mark; last: Mark; moved: boolean } | null>(null)
  // The click that ends a drag is no wish to open it.
  const draggedRef = useRef(false)
  const buttonRef = useRef<HTMLButtonElement>(null)
  const isBare = number === null && markKind(mark) !== 'text'
  const hasGrips = isBare && takesPointer
  const path = useMemo(() => (hasGrips ? outlinePath(mark, view) : ''), [hasGrips, mark, view])
  // Another tool in the middle of a drag takes the grips away, and with them
  // the end of the drag.
  useEffect(() => {
    if (!takesPointer) dragRef.current = null
  }, [takesPointer])
  const pointer = {
    onPointerDown(event: PointerEvent<Element>) {
      const at = placeOf(event)
      if (event.button !== 0 || !at) return
      draggedRef.current = false
      dragRef.current = { x: event.clientX, y: event.clientY, at, from: mark, last: mark, moved: false }
      event.currentTarget.setPointerCapture(event.pointerId)
    },
    onPointerMove(event: PointerEvent<Element>) {
      const drag = dragRef.current
      const at = drag && placeOf(event)
      if (!at) return
      if (!drag.moved && Math.hypot(event.clientX - drag.x, event.clientY - drag.y) < DRAG_FROM) return
      if (!drag.moved) {
        // The keys first: they let go of another mark, and this one is taken after.
        if (isBare) buttonRef.current?.focus()
        onDrag()
      }
      drag.moved = true
      draggedRef.current = true
      const next = movedMark(drag.from, at.x - drag.at.x, at.y - drag.at.y, boxOf(drag.from, view))
      onMove(next.x - drag.last.x, next.y - drag.last.y)
      drag.last = next
    },
    onPointerUp() {
      dragRef.current = null
    },
    onPointerCancel() {
      const drag = dragRef.current
      dragRef.current = null
      if (drag?.moved) onMove(drag.from.x - drag.last.x, drag.from.y - drag.last.y)
    },
    onClick(event: MouseEvent<Element>) {
      // On a line the keys go on from its button.
      if (isBare) buttonRef.current?.focus()
      // A click from the keyboard has no count. One with a pointer leaves a
      // selected mark selected: a drag has just done that.
      if (event.detail === 0 || !(draggedRef.current || (isBare && open))) onOpen()
    },
  }
  return (
    <>
      {hasGrips
        ? GRIPS.map((reach) => (
            <svg // lint-allow no-inline-svg: the person's own drawing
              key={reach}
              aria-hidden="true"
              className={`iii-draw-grips is-${reach}`}
              viewBox={`0 0 ${view.width} ${view.height}`}
              preserveAspectRatio="none"
            >
              <path className="iii-draw-grip" d={path} {...pointer} />
            </svg>
          ))
        : null}
      <button
        ref={buttonRef}
        type="button"
        data-annotation-pin={mark.id}
        className={cn(
          number === null ? 'iii-draw-body' : 'iii-draw-number',
          open && 'is-open',
          (isBare || !takesPointer) && 'is-through',
        )}
        style={number === null ? bodyPlace(mark, view) : numberPlace(mark)}
        title={titleOf(mark, isBare)}
        aria-label={nameOf(mark, number, view)}
        {...(isBare ? { 'aria-pressed': open } : { 'aria-expanded': open })}
        {...pointer}
        onFocus={onFocus}
        onKeyDown={(event) => {
          if (event.key === 'Delete' || event.key === 'Backspace') {
            event.preventDefault()
            onRemove()
            return
          }
          const step = NUDGES[event.key]
          if (!step) return
          event.preventDefault()
          const far = event.shiftKey ? 4 : 1
          onMove(step[0] * far, step[1] * far)
        }}
      >
        {number}
      </button>
    </>
  )
}

function nameOf(mark: Mark, number: number | null, view: Size): string {
  const kind = markKind(mark)
  if (kind === 'text') return `text: ${mark.text}`
  if (number === null) return placeWords(mark, view)
  const about = [mark.label, mark.note].filter(Boolean).join(': ')
  return `mark ${number}, ${KIND_NAMES[kind]}${about ? `: ${about}` : ''}`
}

function titleOf(mark: Mark, isBare: boolean): string {
  if (markKind(mark) === 'text') return 'change the text'
  return isBare ? 'select' : mark.note || mark.label || 'add a note'
}

function numberPlace(mark: Mark): CSSProperties {
  return {
    left: `${mark.x * 100}%`,
    top: `${mark.y * 100}%`,
    ...(mark.color ? ({ '--mark-color': mark.color } as CSSProperties) : {}),
  }
}

function bodyPlace(mark: Mark, view: Size): CSSProperties {
  const box = boxOf(mark, view)
  return {
    left: `${box.left * 100}%`,
    top: `${box.top * 100}%`,
    width: `${(box.right - box.left) * 100}%`,
    height: `${(box.bottom - box.top) * 100}%`,
  }
}
