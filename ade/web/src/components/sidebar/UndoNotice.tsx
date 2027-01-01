import { useEffect, useRef } from 'react'
import { Button } from '@/components/shadcn/button'
import { holdUndo, useUndoNotice } from '@/lib/undo-offers'

/**
 * What was just done to the list, and the way back. It floats over the
 * list's foot, so nothing moves when it comes and goes.
 */
export function UndoNotice() {
  const notice = useUndoNotice()
  const button = useRef<HTMLButtonElement>(null)
  // Once for each: the list may come back to the screen with it still there.
  const focused = useRef<typeof notice>(null)
  useEffect(() => {
    if (!notice?.focus || notice === focused.current) return
    focused.current = notice
    // After a composer that opens in the same moment took the focus.
    const frame = requestAnimationFrame(() => button.current?.focus())
    return () => cancelAnimationFrame(frame)
  }, [notice])
  // A list that goes away under the pointer lets the time run on.
  useEffect(
    () => () => {
      holdUndo('pointer', false)
      holdUndo('focus', false)
    },
    [],
  )
  return (
    <div className="relative">
      <div role="status" className="sr-only">
        {notice ? `${notice.text}. Undo is at the end of the chat list.` : ''}
      </div>
      {notice ? (
        // biome-ignore lint/a11y/noStaticElementInteractions: it only waits while the pointer or the focus is on it; the control is the button.
        <div
          data-undo-notice=""
          className="absolute inset-x-2 bottom-2 z-10 flex items-center justify-between gap-2 rounded-md border border-border bg-popover py-1 pr-1 pl-3 text-body text-popover-foreground shadow-md"
          onMouseEnter={() => holdUndo('pointer', true)}
          onMouseLeave={() => holdUndo('pointer', false)}
          onFocus={() => holdUndo('focus', true)}
          onBlur={() => holdUndo('focus', false)}
        >
          <span className="min-w-0 truncate">{notice.text}</span>
          <Button ref={button} variant="ghost" size="sm" onClick={notice.undo}>
            Undo
          </Button>
        </div>
      ) : null}
    </div>
  )
}
