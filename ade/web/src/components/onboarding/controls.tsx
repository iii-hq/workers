import { Check } from '@iii-workers/icons'
import type { ComponentProps, InputHTMLAttributes, ReactNode } from 'react'
import { Button as SharedButton } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'

type SetupButtonVariant = 'primary' | 'outline' | 'ghost'

const VARIANT = {
  primary: 'default',
  outline: 'secondary',
  ghost: 'quiet',
} as const

/**
 * Setup's buttons are the shared shadcn Button: `primary` for the one
 * action that moves on, `outline` (the shared secondary) for going back,
 * `ghost` (the shared quiet) for skipping. Setup sits on the 36px `lg`
 * step, 48px on a phone; `sm` drops to the shared default.
 */
export function Button({
  className,
  variant = 'primary',
  size,
  ...props
}: Omit<ComponentProps<typeof SharedButton>, 'variant' | 'size'> & {
  variant?: SetupButtonVariant
  size?: 'sm'
}) {
  return (
    <SharedButton
      {...props}
      variant={VARIANT[variant]}
      size={size === 'sm' ? 'default' : 'lg'}
      data-setup-action={size === 'sm' ? undefined : variant}
      className={cn(size !== 'sm' && '@max-lg:h-12', className)}
    />
  )
}

/**
 * A native checkbox, 16px and 20px on a phone: neutral when clear, ink when
 * checked, with the label as its hit target so a row toggles anywhere on its
 * text. Without a label of its own it takes a finger's 44px around it.
 */
export function Checkbox({
  className,
  label,
  ...props
}: Omit<InputHTMLAttributes<HTMLInputElement>, 'type' | 'className'> & {
  className?: string
  label?: ReactNode
}) {
  return (
    <label
      className={cn(
        'group/check inline-flex min-w-0 cursor-pointer items-center gap-2.5 text-body has-disabled:cursor-not-allowed has-disabled:opacity-50 @max-lg:gap-3 @max-lg:text-base',
        label == null &&
          'relative pointer-coarse:after:absolute pointer-coarse:after:-inset-3',
        className,
      )}
    >
      <span className="relative z-1 flex size-4 shrink-0 items-center justify-center @max-lg:size-5">
        <input
          {...props}
          type="checkbox"
          // The empty box keeps a line you can see on card, muted and hover
          // surfaces alike (the `input` token sits one step off all three),
          // and darkens under the pointer so the row reads as pressable.
          className="peer size-full cursor-inherit appearance-none rounded-sm border border-input bg-transparent shadow-xs dark:not-checked:bg-input/30 transition-[background-color,border-color] duration-150 group-hover/check:border-muted-foreground checked:border-primary checked:bg-primary group-hover/check:checked:border-primary focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:ring-offset-2 focus-visible:ring-offset-background disabled:cursor-not-allowed"
        />
        <Check
          className="pointer-events-none absolute size-4 p-px scale-25 text-primary-foreground opacity-0 transition-[opacity,transform] duration-150 ease-[var(--motion-ease-standard)] peer-checked:scale-100 peer-checked:opacity-100 motion-reduce:transition-none"
          strokeWidth={3}
          aria-hidden
        />
      </span>
      {label != null ? <span className="min-w-0 flex-1">{label}</span> : null}
    </label>
  )
}
