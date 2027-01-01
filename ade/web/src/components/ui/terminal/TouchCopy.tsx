import { useState } from 'react'
import { copyTextToClipboard } from '@/lib/clipboard'
import { cn } from '@/lib/utils'
import type { TouchMark } from './src/surface'

/**
 * "Copy" over a terminal in which a finger has marked something: a phone has no
 * key for it, and the terminal's text is no text to the browser.
 */
export function TouchCopy({
  mark,
  onCopied,
}: {
  mark: TouchMark
  onCopied: () => void
}) {
  const [failed, setFailed] = useState<TouchMark | null>(null)
  return (
    <button
      type="button"
      // The focus stays where it is: with the terminal's a keyboard would come or go.
      onMouseDown={(event) => event.preventDefault()}
      onClick={() =>
        void copyTextToClipboard(mark.text).then((copied) =>
          copied ? onCopied() : setFailed(mark),
        )
      }
      className={cn(
        // On the left: a page's own buttons over a terminal stand on the right.
        'absolute left-2 z-10 h-11 touch-manipulation rounded-md bg-ink px-4 font-sans text-bg text-sm',
        // In the half the finger was not in, and above the row of keys.
        mark.low ? 'top-2' : 'bottom-16',
      )}
    >
      {failed === mark ? "Couldn't copy. Try again" : 'Copy'}
    </button>
  )
}
