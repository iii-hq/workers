import { GripVertical } from '@iii-workers/icons'
import { useRef } from 'react'
import { Button } from '@/components/shadcn/button'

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
  const from = useRef<number | null>(null)
  return (
    <Button
      type="button"
      variant="quiet"
      size="icon"
      tabIndex={-1}
      aria-label={`Move ${label}`}
      title="Drag, or use the arrow keys"
      className="-mr-2 cursor-grab touch-none active:cursor-grabbing"
      onClick={(event) => event.stopPropagation()}
      onPointerDown={(event) => {
        event.preventDefault()
        event.stopPropagation()
        event.currentTarget.focus()
        event.currentTarget.setPointerCapture(event.pointerId)
        from.current = event.clientY
      }}
      onPointerMove={(event) => {
        if (from.current === null) return
        const way = event.clientY - from.current
        if (Math.abs(way) < ROW / 2) return
        from.current += Math.sign(way) * ROW
        onMove(way > 0 ? 'down' : 'up')
      }}
      onPointerUp={() => {
        from.current = null
      }}
      onPointerCancel={() => {
        from.current = null
      }}
      onKeyDown={(event) => {
        const step = STEPS[event.key as keyof typeof STEPS]
        if (!step) return
        event.preventDefault()
        event.stopPropagation()
        onMove(step)
      }}
    >
      <GripVertical aria-hidden className="size-4" />
    </Button>
  )
}
