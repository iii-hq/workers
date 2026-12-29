import { Input as InputPrimitive } from '@base-ui/react/input'
import type * as React from 'react'
import { cn } from '@/lib/utils'

/**
 * One line, so nearly always a name, a command, a path or an address: a
 * phone's keyboard leaves it as typed, without a capital at the start or a
 * correction. A field for a sentence passes `autoCapitalize="sentences"` and
 * `autoCorrect="on"`, or is a `Textarea`, which keeps both.
 */
function Input({
  className,
  type,
  autoCapitalize = 'none',
  autoCorrect = 'off',
  ...props
}: React.ComponentProps<'input'>) {
  return (
    <InputPrimitive
      type={type}
      autoCapitalize={autoCapitalize}
      autoCorrect={autoCorrect}
      data-slot="input"
      className={cn(
        'h-9 w-full min-w-0 rounded-field border border-input bg-transparent shadow-xs px-2.5 py-1 text-base transition-colors outline-none file:inline-flex file:h-6 file:border-0 file:bg-transparent file:text-sm file:font-medium file:text-foreground placeholder:text-muted-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/20 disabled:pointer-events-none disabled:cursor-not-allowed disabled:bg-input/50 disabled:opacity-50 aria-invalid:border-destructive aria-invalid:ring-3 aria-invalid:ring-destructive/20 md:text-sm dark:bg-input/30 dark:disabled:bg-input/80 dark:aria-invalid:border-destructive/50 dark:aria-invalid:ring-destructive/40',
        className,
      )}
      {...props}
    />
  )
}

export { Input }
