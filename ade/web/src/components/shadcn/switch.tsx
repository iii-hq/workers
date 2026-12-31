'use client'

import { Switch as SwitchPrimitive } from '@base-ui/react/switch'
import { part } from '@/lib/parts'
import { cn } from '@/lib/utils'

/* A compact toggle. Track and thumb move on one 150ms ease-out; both are
   CSS transitions, so a second press mid-flight reverses from wherever the
   thumb is instead of restarting. */
function Switch({ className, ...props }: SwitchPrimitive.Root.Props) {
  return (
    <SwitchPrimitive.Root
      data-slot="switch"
      {...part('switch')}
      className={cn(
        'peer relative inline-flex h-6 w-10 shrink-0 cursor-pointer items-center rounded-full border border-transparent p-0.5 inset-shadow-xs transition-[background-color,box-shadow] duration-150 ease-out outline-none focus-visible:ring-3 focus-visible:ring-ring/50 data-disabled:cursor-not-allowed data-disabled:opacity-50 data-checked:bg-primary data-unchecked:bg-input data-unchecked:hover:bg-surface-active',
        className,
      )}
      {...props}
    >
      <span
        className="pointer-events-none absolute left-1/2 top-1/2 size-[max(100%,2.75rem)] -translate-1/2 pointer-fine:hidden"
        aria-hidden="true"
      />
      <SwitchPrimitive.Thumb
        data-slot="switch-thumb"
        {...part('switch.thumb')}
        className="pointer-events-none block size-5 rounded-full bg-background shadow-sm transition-transform duration-150 ease-out data-checked:translate-x-4 data-checked:bg-primary-foreground data-unchecked:translate-x-0 dark:data-unchecked:bg-foreground"
      />
    </SwitchPrimitive.Root>
  )
}

export { Switch }
