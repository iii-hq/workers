/**
 * The search field and the rows of the model picker, on Base UI's combobox.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { Combobox as ComboboxPrimitive } from '@base-ui/react/combobox'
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
    <label className="block min-w-0 shrink-0 cursor-text px-4 pt-3">
      <ComboboxPrimitive.Input
          // The wrapping label has no text, so without this the field has no accessible name.
          aria-label={props.placeholder}
          data-slot="combobox-input"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          className={cn(
            // 16px on a phone, or iOS zooms in on the field.
            'h-8 w-full bg-transparent text-base text-ink outline-none placeholder:text-ink-faint sm:text-sm',
            className,
          )}
          {...props}
        />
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
        'flex min-h-8 cursor-pointer items-center rounded-sm px-2 py-1 text-sm text-ink/75 outline-none not-data-disabled:hover:text-ink data-disabled:pointer-events-none data-disabled:cursor-not-allowed data-disabled:text-ink-disabled data-highlighted:bg-ink/4 data-highlighted:text-ink pointer-coarse:min-h-11 [&_svg]:pointer-events-none [&_svg]:shrink-0',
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
        'size-full min-w-0',
        className,
      )}
      data-slot="combobox-list"
      {...props}
    />
  )
}
