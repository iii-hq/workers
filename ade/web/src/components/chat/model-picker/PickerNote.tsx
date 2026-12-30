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
      className="flex shrink-0 flex-col gap-1 px-4 pb-2 text-xs in-data-[picker-look=t3]:border-t in-data-[picker-look=t3]:border-edge in-data-[picker-look=t3]:px-3 in-data-[picker-look=t3]:pt-2 text-ink-faint"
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
