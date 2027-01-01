import { ShieldAlert, Undo2 } from '@iii-workers/icons'
import { Dialog, DialogContent, DialogTitle } from '@/components/shadcn/dialog'
import { ThumbButton } from '@/components/ui/ThumbButton'
import { cn } from '@/lib/utils'
import { useArmed } from './use-armed'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

interface FullModeConfirmDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  onConfirm: () => void
  /**
   * Context-aware copy. The global Settings flow phrases it as
   * "for every new conversation"; the in-chat picker phrases it as
   * "for this conversation". The default works for the in-chat case.
   */
  scope?: 'conversation' | 'default'
}

interface FullModeConfirmContentProps {
  onCancel: () => void
  onConfirm: () => void
  scope?: 'conversation' | 'default'
  className?: string
}

/** Shared warning body for modal and in-sheet confirmation flows. */
export function FullModeConfirmContent({
  onCancel,
  onConfirm,
  scope = 'conversation',
  className,
}: FullModeConfirmContentProps) {
  const target =
    scope === 'default' ? 'every new conversation' : 'this conversation'
  // On a phone it takes the place of the row that was just pressed.
  const { armed, guard, press } = useArmed('full')
  return (
    <div className={cn('flex flex-col gap-3 font-inter text-ink', className)}>
      <p className="flex gap-2.5 text-sm text-pretty">
        <ShieldAlert
          aria-hidden="true"
          className="mt-0.5 size-4 shrink-0 text-attention"
        />
        <span>
          In full mode every function runs in {target} with no prompt, including
          file writes, shell commands and messages.
        </span>
      </p>
      <p className="flex gap-2.5 text-sm text-pretty text-ink-faint">
        <Undo2 aria-hidden="true" className="mt-0.5 size-4 shrink-0" />
        <span>
          Switch back to manual or auto from the mode picker at any time.
        </span>
      </p>
      {/* The way out is the easy one: it is nearest to the thumb and carries
          the fill. */}
      <div className="mt-2 flex flex-col gap-2 sm:flex-row sm:justify-end">
        <ThumbButton
          type="button"
          variant="secondary"
          onClick={guard(onConfirm)}
          aria-disabled={!armed || undefined}
          {...press}
        >
          <span className="text-attention">Enable full</span>
        </ThumbButton>
        <ThumbButton type="button" onClick={onCancel}>
          Cancel
        </ThumbButton>
      </div>
    </div>
  )
}

export function FullModeConfirmDialog({
  open,
  onOpenChange,
  onConfirm,
  scope = 'conversation',
}: FullModeConfirmDialogProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent variant="sheet" className="sm:max-w-md">
        <DialogTitle>Enable full permissions?</DialogTitle>
        <FullModeConfirmContent
          scope={scope}
          className="mt-3"
          onCancel={() => onOpenChange(false)}
          onConfirm={() => {
            onConfirm()
            onOpenChange(false)
          }}
        />
      </DialogContent>
    </Dialog>
  )
}
