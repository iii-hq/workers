import { LayoutGrid } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'
import type { PickerLook } from '../look'

// viewport: phone chrome — the max-sm utilities here are the console's
// phone-vs-desktop presentation (what a narrow line leaves out), not pane
// layout; see viewport-breakpoint-conformance.test.ts.

export const LastLine: PickerLook['LastLine'] = ({ children, onManage }) => (
  // Of who serves the model only the "i": its words are in there.
  <div
    className={cn(
      'flex h-11 shrink-0 items-center border-t border-edge px-1.5 [&_[data-model-details-trigger]_.truncate]:sr-only',
      onManage && 'max-sm:[&_fieldset>[aria-hidden]]:hidden',
    )}
  >
    {onManage ? (
      <Button
        type="button"
        variant="quiet"
        className="shrink-0"
        onClick={onManage}
      >
        <LayoutGrid aria-hidden className="size-4" />
        Manage models
      </Button>
    ) : null}
    {children}
  </div>
)
