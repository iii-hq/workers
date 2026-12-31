import { useEffect, useState } from 'react'
import { useMediaQuery } from '@/hooks/use-media-query'
import { copyTextToClipboard } from '@/lib/clipboard'

/**
 * "Copy" over a terminal in which a finger has marked something: a phone has no
 * key for it, and the terminal's text is no text to the browser.
 */
export function TouchCopy({
  onMarked,
  read,
  clear,
}: {
  /** Calls back at each change of the mark; returns the unsubscribe function. */
  onMarked: (listener: () => void) => () => void
  read: () => string
  clear: () => void
}) {
  const touch = useMediaQuery('(pointer: coarse)')
  const [marked, setMarked] = useState(false)
  useEffect(() => {
    if (!touch) return
    const look = () => setMarked(read() !== '')
    look()
    return onMarked(look)
  }, [touch, onMarked, read])
  if (!touch || !marked) return null
  return (
    <button
      type="button"
      // The focus stays where it is: with the terminal's a keyboard would come or go.
      onMouseDown={(event) => event.preventDefault()}
      onClick={() =>
        void copyTextToClipboard(read()).then((copied) => copied && clear())
      }
      className="absolute top-2 right-2 z-10 h-11 touch-manipulation rounded-md bg-ink px-4 font-sans text-bg text-sm"
    >
      Copy
    </button>
  )
}
