import { cn } from '@/lib/utils'
import { Input, type InputProps } from './Input'

/** The provider card's field, with aligned digits for token limits. */
export function ProviderSettingsInput({
  numeric = false,
  className,
  ...props
}: InputProps & { numeric?: boolean }) {
  return (
    <Input
      {...props}
      className={cn(
        'h-10 rounded-md bg-transparent px-3.5 text-sm text-ink ring-1 ring-inset ring-input placeholder:text-ink-ghost dark:bg-input/30 focus:border-transparent focus:ring-ring/50',
        numeric && 'tabular-nums',
        className,
      )}
    />
  )
}
