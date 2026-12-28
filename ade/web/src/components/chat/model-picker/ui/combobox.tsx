/**
 * The search field and the rows of the model picker, on Base UI's combobox.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { Combobox as ComboboxPrimitive } from '@base-ui/react/combobox'
import { Search as SearchIcon } from '@iii-workers/icons'
import type { ComponentProps, Ref } from 'react'
import { cn } from '@/lib/utils'

// viewport: phone chrome — the sm and max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, stacked columns, 16px text), not
// pane layout; see viewport-breakpoint-conformance.test.ts.

export const Combobox = ComboboxPrimitive.Root

export function ComboboxSearchInput({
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

export function ComboboxItem({
  className,
  children,
  selectedFill = true,
  ...props
}: ComboboxPrimitive.Item.Props & {
  /** Off for rows that mark selection themselves, so a fill only means hover or highlight. */
  selectedFill?: boolean
}) {
  return (
    <ComboboxPrimitive.Item
      className={cn(
        'flex min-h-8 cursor-pointer items-center rounded-sm px-2 py-1 text-sm outline-none not-data-disabled:hover:bg-surface-hover data-disabled:pointer-events-none data-disabled:cursor-not-allowed data-disabled:opacity-64 data-highlighted:bg-surface-hover pointer-coarse:min-h-11 [&_svg]:pointer-events-none [&_svg]:shrink-0',
        selectedFill && 'data-selected:bg-surface-selected',
        className,
        'forced-colors:data-highlighted:outline-2 forced-colors:data-highlighted:outline-solid forced-colors:data-highlighted:-outline-offset-2',
      )}
      data-slot="combobox-item"
      {...props}
    >
      <div
        className="flex min-w-0 flex-1 items-center gap-2"
        data-slot="combobox-item-content"
      >
        {children}
      </div>
    </ComboboxPrimitive.Item>
  )
}

export function ComboboxEmpty({
  className,
  ...props
}: ComboboxPrimitive.Empty.Props) {
  return (
    <ComboboxPrimitive.Empty
      className={cn(
        'text-center text-sm text-ink-faint not-empty:p-2',
        className,
      )}
      data-slot="combobox-empty"
      {...props}
    />
  )
}

/** The list around a virtualizer that owns the scrolling. */
export function ComboboxListVirtualized({
  className,
  ...props
}: ComponentProps<typeof ComboboxPrimitive.List>) {
  return (
    <ComboboxPrimitive.List
      className={cn(
        'size-full min-w-0 not-empty:px-1 not-empty:py-1',
        className,
      )}
      data-slot="combobox-list"
      {...props}
    />
  )
}
