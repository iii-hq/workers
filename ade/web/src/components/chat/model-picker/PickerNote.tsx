import { Lock } from '@iii-workers/icons'
import type { ReactNode } from 'react'

/**
 * Under the list, so that one that comes or goes moves no row: why nothing can
 * be changed, and what a pick would do to the chat.
 */
export function PickerNote({
  locked,
  error,
  children,
}: {
  locked: string | null
  error?: string | null
  children: ReactNode
}) {
  return (
    <div
      role="note"
      className="flex shrink-0 flex-col gap-1 border-t border-edge px-3 py-2 text-xs text-ink-faint"
    >
      {locked ? (
        <p data-model-locked className="flex items-start gap-2">
          <Lock aria-hidden className="size-4 shrink-0" />
          {locked}
        </p>
      ) : null}
      {error ? (
        <p role="alert" className="text-alert">
          {error}
        </p>
      ) : null}
      {children ? <p data-harness-note>{children}</p> : null}
    </div>
  )
}
