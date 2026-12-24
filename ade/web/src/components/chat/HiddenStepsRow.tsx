import { ChevronDown } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'
import type { HiddenSteps } from './detail-level'

/** The one line a turn keeps for the steps the detail level hides, and the way
 *  to them and back. */
export function HiddenStepsRow({
  steps,
  onToggle,
}: {
  steps: HiddenSteps
  onToggle: () => void
}) {
  const noun = steps.count === 1 ? 'step' : 'steps'
  return (
    <Button
      type="button"
      variant="quiet"
      aria-expanded={steps.open}
      onClick={onToggle}
      data-hidden-steps={steps.count}
      className="-ml-3"
    >
      {steps.open
        ? `Hide ${steps.count} ${noun}`
        : `Show ${steps.count} hidden ${noun}`}
      <ChevronDown aria-hidden className={cn(steps.open && 'rotate-180')} />
    </Button>
  )
}
