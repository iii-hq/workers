import type { ComponentProps } from 'react'
import { Input } from '@/components/shadcn/input'

/** The settings sidebar's search: room for the magnifier before the text
 *  and for the clear button or the `/` hint behind it. */
export function SettingsSearchInput(
  props: Omit<ComponentProps<typeof Input>, 'className'>,
) {
  return (
    <Input
      {...props}
      className="h-9 rounded-md border-border bg-card pl-8 pr-8 text-sm shadow-none placeholder:text-ink-ghost pointer-coarse:h-11 [&::-webkit-search-cancel-button]:hidden"
    />
  )
}
