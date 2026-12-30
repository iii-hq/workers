import { cn } from '@/lib/utils'
import type { ItemAction } from '../types'

/** What else an action does, said before it is pressed. */
export function Also({
  action,
  className,
}: {
  action: Pick<ItemAction, 'also'> | undefined
  className?: string
}) {
  return action?.also?.map((sentence) => (
    <p key={sentence} className={cn('text-xs text-ink-faint', className)}>
      {sentence}
    </p>
  ))
}
