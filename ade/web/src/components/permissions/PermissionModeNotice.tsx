import { Button } from '@/components/ui/Button'
import { StatusPanel } from '@/components/ui/StatusPanel'
import type { ModeNotice } from '@/hooks/use-approval-settings'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import { MODES } from './PermissionModePicker'

const labelOf = (mode: PermissionMode) =>
  MODES.find(({ value }) => value === mode)?.label ?? mode

function words(notice: ModeNotice): { headline: string; detail: string } {
  switch (notice.kind) {
    case 'refused':
      return { headline: 'Permission mode not changed', detail: notice.reason }
    case 'unanswered':
      return {
        headline: 'Permission mode not confirmed',
        detail: `approval-gate has not confirmed it, so ${labelOf(notice.asked)} may still take effect. The mode shown is the one that holds; it changes here as soon as that does.`,
      }
    case 'late':
      return {
        headline: `Permission mode is now ${labelOf(notice.mode)}`,
        detail:
          'It was picked in another window, or approval-gate stored an earlier pick late.',
      }
  }
}

/** What became of a pick of the permission mode that did not take effect. */
export function PermissionModeNotice({
  notice,
  onDismiss,
}: {
  notice: ModeNotice
  onDismiss: () => void
}) {
  return (
    <StatusPanel
      role="alert"
      variant="alert"
      className="mb-2"
      {...words(notice)}
      action={
        <Button variant="ghost" size="sm" onClick={onDismiss}>
          Dismiss
        </Button>
      }
    />
  )
}
