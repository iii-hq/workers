import { useEffect, useRef } from 'react'
import { Button } from '@/components/shadcn/button'
import { holdUndo, useUndoNotice } from '@/lib/undo-offers'
import { cn } from '@/lib/utils'

/**
 * What was just done to the list, and the way back. It floats over the
 * list's foot, so nothing moves when it comes and goes.
 */
export function UndoNotice({ narrow = false }: { narrow?: boolean }) {
  const notice = useUndoNotice()
  const button = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    if (!notice?.focus) return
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
          className={cn(
            'absolute z-10 flex items-center justify-between gap-2 border border-input bg-popover text-popover-foreground shadow-floating',
            narrow
              ? 'inset-x-4 bottom-4 min-h-12 rounded-xl py-0.5 pr-1 pl-4 text-base'
              : 'inset-x-2 bottom-2 rounded-lg py-1 pr-1 pl-3 text-body',
          )}
          onMouseEnter={() => holdUndo('pointer', true)}
          onMouseLeave={() => holdUndo('pointer', false)}
          onFocus={() => holdUndo('focus', true)}
          onBlur={() => holdUndo('focus', false)}
        >
          <span className="min-w-0 truncate">{notice.text}</span>
          <Button
            ref={button}
            variant="ghost"
            size={narrow ? 'touch' : 'sm'}
            onClick={notice.undo}
          >
            Undo
          </Button>
        </div>
      ) : null}
    </div>
  )
}
