import { GripVertical } from '@iii-workers/icons'
import { useEffect, useLayoutEffect, useRef } from 'react'
import { Button } from '@/components/shadcn/button'
import { keepTyped } from './keep-typed'

const STEPS = {
  ArrowUp: 'up',
  ArrowDown: 'down',
  Home: 'first',
  End: 'last',
} as const

/** Past the middle of the next row the star takes its place. */
const ROW = 42

/** Moves a starred model among the others: by dragging it, or by the arrows. */
export function Grip({
  label,
  onMove,
}: {
  label: string
  onMove: (step: 'up' | 'down' | 'first' | 'last') => void
}) {
  // The row moves in the page while it is dragged, and with it goes the
  // pointer's capture: so it is followed on the window.
  const latest = useRef(onMove)
  useLayoutEffect(() => {
    latest.current = onMove
  })
  const stop = useRef(() => {})
  useEffect(() => () => stop.current(), [])
  const drag = (start: number) => {
    stop.current()
    let from = start
    const follow = (event: PointerEvent) => {
      // Let go where nobody heard it.
      if (event.buttons === 0) return stop.current()
      const way = event.clientY - from
      if (Math.abs(way) < ROW / 2) return
      from += Math.sign(way) * ROW
      latest.current(way > 0 ? 'down' : 'up')
    }
    const gone = new AbortController()
    const { signal } = gone
    stop.current = () => gone.abort()
    window.addEventListener('pointermove', follow, { signal })
    window.addEventListener('pointerup', stop.current, { signal })
    window.addEventListener('pointercancel', stop.current, { signal })
  }
  return (
    <Button
      type="button"
      variant="quiet"
      size="icon"
      aria-label={`Move ${label}`}
      title="Drag, or use the arrow keys"
      className="-mr-2 cursor-grab touch-none active:cursor-grabbing"
      onClick={(event) => event.stopPropagation()}
      onPointerDown={(event) => {
        event.preventDefault()
        event.stopPropagation()
        event.currentTarget.focus()
        drag(event.clientY)
      }}
      onKeyDown={(event) => {
        keepTyped(event)
        const step = STEPS[event.key as keyof typeof STEPS]
        if (!step) return
        event.preventDefault()
        onMove(step)
      }}
    >
      <GripVertical aria-hidden className="size-4" />
    </Button>
  )
}
