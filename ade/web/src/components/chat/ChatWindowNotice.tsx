import { X } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { IconButton } from '@/components/ui/IconButton'

/** A word about the window, over the page; `onDismiss` where it stays until read. */
export function ChatWindowNotice({
  children,
  onDismiss,
}: {
  children: ReactNode
  onDismiss?: () => void
}) {
  return (
    <div className="pointer-events-none fixed top-14 left-1/2 z-50 w-max max-w-[min(32rem,calc(100vw-2rem))] -translate-x-1/2">
      <div
        data-chat-window-notice=""
        className="pointer-events-auto flex items-center gap-2 rounded-lg bg-popover py-1.5 pr-1.5 pl-3.5 font-inter text-sm text-popover-foreground shadow-md ring-1 ring-popover-edge"
      >
        <p className="min-w-0 py-1 pr-2">{children}</p>
        {onDismiss ? (
          <IconButton label="Dismiss" size="sm" onClick={onDismiss}>
            <X aria-hidden />
          </IconButton>
        ) : null}
      </div>
    </div>
  )
}
