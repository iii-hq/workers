import { type ComponentProps, useId } from 'react'
import { Button } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'

/** A button that says why it is grey, when pointed at and to a screen reader. */
export function ReasonButton({
  why,
  disabled,
  className,
  ...props
}: Omit<ComponentProps<typeof Button>, 'className'> & {
  why?: string
  className?: string
}) {
  const id = useId()
  return (
    // The hint is out here: nothing can point at a grey button itself.
    <span title={why} className={cn('inline-flex', className)}>
      <Button
        {...props}
        disabled={disabled || !!why}
        aria-describedby={why ? id : undefined}
      />
      {why ? (
        <span id={id} className="sr-only">
          {why}
        </span>
      ) : null}
    </span>
  )
}
