import { Combobox as ComboboxPrimitive } from '@base-ui/react/combobox'
import type { Ref } from 'react'

// viewport: phone chrome — the sm and max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, stacked columns, 16px text), not
// pane layout; see viewport-breakpoint-conformance.test.ts.

export function SearchInput(
  props: ComboboxPrimitive.Input.Props & { ref?: Ref<HTMLInputElement> },
) {
  return (
    // biome-ignore lint/a11y/noLabelWithoutControl: the input inside is its control
    <label className="block min-w-0 shrink-0 cursor-text px-4 pt-3">
      <ComboboxPrimitive.Input
        // The wrapping label has no text, so without this the field has no accessible name.
        aria-label={props.placeholder}
        data-slot="combobox-input"
        autoCapitalize="none"
        autoCorrect="off"
        spellCheck={false}
        // 16px on a phone, or iOS zooms in on the field.
        className="h-8 w-full bg-transparent text-base text-ink outline-none placeholder:text-ink-faint sm:text-sm"
        {...props}
      />
    </label>
  )
}
