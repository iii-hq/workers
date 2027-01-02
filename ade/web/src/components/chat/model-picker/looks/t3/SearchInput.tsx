/**
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { Combobox as ComboboxPrimitive } from '@base-ui/react/combobox'
import { Search as SearchIcon } from '@iii-workers/icons'
import type { Ref } from 'react'
import { cn } from '@/lib/utils'

// viewport: phone chrome — the sm and max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, stacked columns, 16px text), not
// pane layout; see viewport-breakpoint-conformance.test.ts.

export function SearchInput({
  className,
  ...props
}: ComboboxPrimitive.Input.Props & { ref?: Ref<HTMLInputElement> }) {
  return (
    // biome-ignore lint/a11y/noLabelWithoutControl: the input inside is its control
    <label className="block min-w-0 shrink-0 cursor-text px-3 pt-2.5">
      <div className="relative -translate-y-px border-b border-border/70 pb-1.5 transition-colors focus-within:border-ring">
        <SearchIcon
          aria-hidden
          className="pointer-events-none absolute top-1.5 left-0 size-4 shrink-0 text-ink-faint"
        />
        <ComboboxPrimitive.Input
          // The wrapping label has no text, so without this the field has no accessible name.
          aria-label={props.placeholder}
          data-slot="combobox-input"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          className={cn(
            // 16px on a phone, or iOS zooms in on the field.
            'h-6.5 w-full bg-transparent pl-6 text-base leading-6.5 text-ink outline-none placeholder:text-ink-faint sm:text-sm',
            className,
          )}
          {...props}
        />
      </div>
    </label>
  )
}
