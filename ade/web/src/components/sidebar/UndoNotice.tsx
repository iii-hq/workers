import { X } from '@iii-workers/icons'
import { useEffect, useRef } from 'react'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import { tellListFailure, useListFailure } from '@/lib/list-failure'
import { holdUndo, useUndoNotice } from '@/lib/undo-offers'
import { cn } from '@/lib/utils'

/**
 * What was just done to the list, and the way back. It floats over the
 * list's foot, so nothing moves when it comes and goes.
 */
export function UndoNotice() {
  const notice = useUndoNotice()
  const failure = useListFailure()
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
      {failure ? (
        <div
          role="alert"
          className={cn(
            'absolute inset-x-2 z-10 flex items-start justify-between gap-2 rounded-md border border-border bg-popover py-1.5 pr-1 pl-3 text-body text-alert-strong shadow-md',
            notice ? 'bottom-13' : 'bottom-2',
          )}
        >
          <span className="line-clamp-4 min-w-0 py-1 break-words">
            {failure}
          </span>
          <IconButton
            label="Dismiss"
            size="sm"
            onClick={() => tellListFailure(null)}
          >
            <X aria-hidden />
          </IconButton>
        </div>
      ) : null}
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
