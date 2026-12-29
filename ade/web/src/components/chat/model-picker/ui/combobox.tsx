/**
 * The search field and the rows of the model picker, on Base UI's combobox.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { Combobox as ComboboxPrimitive } from '@base-ui/react/combobox'
import type { ComponentProps } from 'react'
import { cn } from '@/lib/utils'

export const Combobox = ComboboxPrimitive.Root

export function ComboboxItem({
  className,
  children,
  ...props
}: ComboboxPrimitive.Item.Props) {
  return (
    <ComboboxPrimitive.Item
      className={cn(
        'flex min-h-8 cursor-pointer items-center rounded-sm px-2 py-1 text-sm outline-none data-disabled:pointer-events-none data-disabled:cursor-not-allowed pointer-coarse:min-h-11 [&_svg]:pointer-events-none [&_svg]:shrink-0',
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
