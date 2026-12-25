/* From T3 Code (https://github.com/pingdotgg/t3code, commit c97991e97859), MIT,
   Copyright (c) 2026 T3 Tools Inc. See ade/NOTICE. */
import { Check } from '@iii-workers/icons'
import { cn } from '@/lib/utils'

// Drawn instead of using a Radio: a radio group's arrow keys select options
// and would trip the single-select auto-advance.
export function OptionRadio({ checked }: { checked: boolean }) {
  return (
    <span
      aria-hidden
      className={cn(
        'inline-flex size-4 shrink-0 items-center justify-center rounded-full border',
        checked
          ? 'border-primary bg-primary'
          : 'border-ink-ghost bg-background',
      )}
    >
      {checked ? (
        <span className="size-1.5 rounded-full bg-primary-foreground" />
      ) : null}
    </span>
  )
}

/** Checkbox's look without its hidden input, for a row that is itself the button. */
export function CheckboxMark({ checked }: { checked: boolean }) {
  return (
    <span
      aria-hidden
      className={cn(
        'inline-flex size-4 shrink-0 items-center justify-center rounded-sm border',
        checked
          ? 'border-primary bg-primary text-primary-foreground'
          : 'border-ink-ghost bg-background',
      )}
    >
      {checked ? <Check className="size-3.5" /> : null}
    </span>
  )
}
