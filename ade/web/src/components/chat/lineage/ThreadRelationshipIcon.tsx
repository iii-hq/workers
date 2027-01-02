/**
 * From T3 Code (apps/web/src/components/chat/ThreadRelationshipIcon.tsx at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the console's tokens and `HarnessMark`; no account badges and
 * no transfer states; "Disconnected", which T3 has no word for.
 */
import { Bot, type LucideIcon } from '@iii-workers/icons'
import type { HarnessEntry } from '@/lib/harnesses'
import { cn } from '@/lib/utils'
import { HarnessMark } from '../HarnessMark'

export type LineageHarness = Pick<
  HarnessEntry,
  'id' | 'name' | 'mark' | 'icon_svg'
>

export function threadRelationshipStatusLabel(status: string | null): string {
  switch (status) {
    case 'running':
      return 'Running'
    case 'pending':
      return 'Queued'
    case 'waiting':
      return 'Waiting'
    case 'completed':
      return 'Done'
    case 'limited':
      return 'Limited'
    case 'failed':
      return 'Failed'
    case 'interrupted':
      return 'Stopped'
    case 'idle':
      return 'Idle'
    case 'disconnected':
      return 'Disconnected'
    default:
      return 'Unknown'
  }
}

export function ThreadRelationshipIcon({
  harness,
  status,
  fallbackIcon: FallbackIcon = Bot,
}: {
  harness?: LineageHarness
  status: string | null
  fallbackIcon?: LucideIcon
}) {
  return (
    <span className="relative inline-flex h-4 min-w-4 shrink-0 items-center justify-center text-ink-faint">
      {harness ? (
        <HarnessMark harness={harness} />
      ) : (
        <FallbackIcon aria-hidden className="size-4 shrink-0" />
      )}
      <span
        data-status-dot={status ?? ''}
        className={cn(
          'absolute -bottom-1 left-3 size-2 rounded-full border-2 border-card',
          status === 'running' || status === 'pending' || status === 'waiting'
            ? 'bg-accent'
            : status === 'limited'
              ? 'bg-warn'
              : status === 'failed'
                ? 'bg-alert'
                : // Also one that is done: a green dot would read as at work.
                  'bg-ink-ghost',
        )}
        aria-hidden="true"
      />
    </span>
  )
}
