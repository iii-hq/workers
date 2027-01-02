import { useRef } from 'react'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { useHarnessModels } from '@/hooks/use-harness-models'
import type { HarnessEntry } from '@/lib/harnesses'
import { ShownModels } from './ShownModels'

/** Which of a harness's own models the picker lists. */
export function HarnessModelsDialog({
  harness,
  onClose,
}: {
  harness: HarnessEntry
  onClose: () => void
}) {
  const popup = useRef<HTMLDivElement>(null)
  const { options, state } = useHarnessModels([harness.id])(harness.id)
  return (
    <Dialog open onOpenChange={(open) => (open ? undefined : onClose())}>
      {/* Opens on itself: the first control hides every model. */}
      <DialogContent
        ref={popup}
        initialFocus={popup}
        className="flex max-h-11/12 flex-col"
      >
        <DialogHeader>
          <DialogTitle>{harness.name}</DialogTitle>
          <DialogDescription>
            A chat keeps its model when you hide it.
          </DialogDescription>
        </DialogHeader>
        {options.length > 0 ? (
          <div className="min-h-0 overflow-y-auto">
            <ShownModels harness={harness.id} options={options} />
          </div>
        ) : (
          <p role="status" className="text-sm text-ink-faint">
            {state === 'loading'
              ? 'Loading models…'
              : state === 'failed'
                ? `${harness.name} did not answer.`
                : `${harness.name} lists no models.`}
          </p>
        )}
      </DialogContent>
    </Dialog>
  )
}
