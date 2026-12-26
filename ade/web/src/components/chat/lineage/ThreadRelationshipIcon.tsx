/**
 * From T3 Code (apps/web/src/components/chat/ThreadRelationshipIcon.tsx at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the console's tokens; no transfer states; "Disconnected",
 * which T3 has no word for.
 */
import { Bot, type LucideIcon } from '@iii-workers/icons'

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
  fallbackIcon: FallbackIcon = Bot,
}: {
  fallbackIcon?: LucideIcon
}) {
  return <FallbackIcon aria-hidden className="size-4 shrink-0 text-ink-faint" />
}
