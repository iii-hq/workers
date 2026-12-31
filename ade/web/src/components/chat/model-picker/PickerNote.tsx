import { Lock } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { useChosenLook } from '@/lib/model-picker-look'
import { cn } from '@/lib/utils'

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
  const { look } = useChosenLook()
  return (
    <div
      role="note"
      className={cn(
        'flex shrink-0 flex-col gap-1 text-xs text-ink-faint',
        look.classes.note,
      )}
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
