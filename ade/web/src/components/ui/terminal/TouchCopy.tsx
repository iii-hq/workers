import { type RefObject, useEffect, useState } from 'react'
import { useMediaQuery } from '@/hooks/use-media-query'
import { copyTextToClipboard } from '@/lib/clipboard'
import { cn } from '@/lib/utils'

/**
 * "Copy" over a terminal in which a finger has marked something: a phone has no
 * key for it, and the terminal's text is no text to the browser.
 */
export function TouchCopy({
  terminal,
  onMarked,
  read,
  clear,
}: {
  terminal: RefObject<HTMLElement | null>
  /** Calls back at each change of the mark; returns the unsubscribe function. */
  onMarked: (listener: () => void) => () => void
  read: () => string
  clear: () => void
}) {
  const touch = useMediaQuery('(pointer: coarse)')
  const [at, setAt] = useState<'top' | 'bottom' | null>(null)
  useEffect(() => {
    const node = terminal.current
    if (!touch || !node) return
    // In the half the finger is not in, so that it covers nothing it marks.
    let low = true
    const follow = ({ clientY }: PointerEvent) => {
      const { top, height } = node.getBoundingClientRect()
      low = clientY - top > height / 2
    }
    const look = () => setAt(read() === '' ? null : low ? 'top' : 'bottom')
    look()
    const options = { capture: true, passive: true }
    node.addEventListener('pointerdown', follow, options)
    node.addEventListener('pointermove', follow, options)
    const off = onMarked(look)
    return () => {
      node.removeEventListener('pointerdown', follow, options)
      node.removeEventListener('pointermove', follow, options)
      off()
    }
  }, [touch, terminal, onMarked, read])
  if (!touch || !at) return null
  return (
    <button
      type="button"
      // The focus stays where it is: with the terminal's a keyboard would come or go.
      onMouseDown={(event) => event.preventDefault()}
      onClick={() =>
        void copyTextToClipboard(read()).then((copied) => copied && clear())
      }
      className={cn(
        'absolute right-2 z-10 h-11 touch-manipulation rounded-md bg-ink px-4 font-sans text-bg text-sm',
        // Above the row of keys, which is there while the terminal has the focus.
        at === 'top' ? 'top-2' : 'bottom-16',
      )}
    >
      Copy
    </button>
  )
}
