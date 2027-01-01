import { type ReactNode, type RefObject, useLayoutEffect, useRef } from 'react'
import { createPortal } from 'react-dom'
import { stackTop } from '../../lexical/FlipMenu'

const GAP = 8
const SAFE = 12

/**
 * At the card's width, above it and what belongs to it (the folder, queued
 * messages), or below it when the list would not fit there. On the page and
 * not in the pane, which would cut it off.
 */
export function MenuFrame({
  frameRef,
  children,
}: {
  frameRef: RefObject<HTMLElement | null>
  children: ReactNode
}) {
  const ref = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const place = () => {
      const [menu, frame] = [ref.current, frameRef.current]
      if (!menu || !frame) return
      const { left, width, bottom } = frame.getBoundingClientRect()
      menu.style.left = `${left}px`
      menu.style.width = `${width}px`
      const above = stackTop(frame) - GAP - menu.offsetHeight
      menu.style.top = `${above >= SAFE ? above : bottom + GAP}px`
    }
    place()
    const sizes = new ResizeObserver(place)
    if (ref.current) sizes.observe(ref.current)
    if (frameRef.current) sizes.observe(frameRef.current)
    window.addEventListener('resize', place)
    document.addEventListener('scroll', place, true)
    return () => {
      sizes.disconnect()
      window.removeEventListener('resize', place)
      document.removeEventListener('scroll', place, true)
    }
  }, [frameRef])
  return createPortal(
    <div
      ref={ref}
      data-composer-menu=""
      className="fixed z-50 flex max-h-[min(50vh,22rem)] flex-col overflow-hidden rounded-xl bg-popover font-inter text-sm shadow-floating ring-1 ring-popover-edge"
    >
      {children}
    </div>,
    document.body,
  )
}
