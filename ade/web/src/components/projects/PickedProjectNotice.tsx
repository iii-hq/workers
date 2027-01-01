import { Button } from '@/components/shadcn/button'
import { StatusPanel } from '@/components/ui/StatusPanel'
import type { PickedProblem } from '@/hooks/use-picked-project'

/** The picked project or its folder is gone. */
export function PickedProjectNotice({
  problem,
  onChoose,
  onDismiss,
}: {
  problem: PickedProblem
  onChoose: () => void
  onDismiss: () => void
}) {
  return (
    <StatusPanel
      role="alert"
      variant="warn"
      headline={problem.headline}
      detail={problem.detail}
      action={
        <>
          <Button variant="secondary" size="sm" onClick={onChoose}>
            Choose a project
          </Button>
          <Button variant="quiet" size="sm" onClick={onDismiss}>
            Dismiss
          </Button>
        </>
      }
    />
  )
}
