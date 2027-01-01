import { type ReactNode, useEffect } from 'react'
import { createPortal } from 'react-dom'
import { DotMatrix } from '@/components/ui/DotMatrix'
import type { RowActivity } from '@/lib/chat-row-activity'

// viewport: phone chrome — the card's actions are 44px and share its width
// in the phone layout; see viewport-breakpoint-conformance.test.ts.

/**
 * The full-window card the engine overlays share (the engine dropped, a
 * switch to another engine): the workspace blurred under a scrim and kept
 * out of reach, one card with the chat list's dot-matrix glyph scaled up,
 * a title, a line, and the actions.
 */
export function EngineOverlayCard({
  overlay,
  activity,
  title,
  detail,
  urgent,
  children,
}: {
  /** `data-engine-overlay`, for tests and screenshots. */
  overlay: string
  activity: RowActivity
  title: string
  detail: ReactNode
  /** An alert (assertive) rather than a status. */
  urgent?: boolean
  children?: ReactNode
}) {
  // The workspace under the card is stale: keep keyboard focus out of it.
  useEffect(() => {
    const root = document.getElementById('root')
    if (!root) return
    root.inert = true
    return () => {
      root.inert = false
    }
  }, [])

  return createPortal(
    <div
      data-engine-overlay={overlay}
      className="fixed inset-0 isolate z-[70] grid place-items-center bg-scrim p-4 duration-200 animate-in fade-in-0 supports-backdrop-filter:backdrop-blur-xs"
    >
      <div
        role={urgent ? 'alert' : 'status'}
        aria-live={urgent ? 'assertive' : 'polite'}
        aria-atomic
        className="flex w-full max-w-sm flex-col items-center gap-4 rounded-xl bg-dialog-surface px-6 pt-7 pb-5 text-center font-inter text-sm text-popover-foreground shadow-floating ring-1 ring-dialog-edge duration-200 animate-in fade-in-0 zoom-in-95"
      >
        <span className="grid size-12 place-items-center rounded-full bg-muted">
          <DotMatrix key={activity} activity={activity} className="scale-150" />
        </span>
        <div className="flex flex-col gap-1">
          <p className="text-base font-semibold text-ink">{title}</p>
          <p className="text-pretty text-ink-faint">{detail}</p>
        </div>
        {children ? (
          <div className="flex flex-wrap items-center justify-center gap-2 max-sm:self-stretch max-sm:*:h-11 max-sm:*:flex-1">
            {children}
          </div>
        ) : null}
      </div>
    </div>,
    document.body,
  )
}
