import * as React from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { cn } from '@/lib/utils'
import { Button, type ButtonProps } from './Button'

const SIZE = {
  xs: 'icon-xs',
  sm: 'icon-sm',
  md: 'icon',
  lg: 'icon-lg',
  touch: 'icon-touch',
} as const

export interface IconButtonProps extends Omit<ButtonProps, 'size'> {
  label: string
  /** Keep controls legible on the dark viewer. */
  surface?: 'picture'
  /** The square, on the control-height scale: xs 24, sm 28, md 32 (default),
   *  lg 36, touch 44. */
  size?: keyof typeof SIZE
  tooltip?: React.ReactNode | false
  tooltipSide?: 'top' | 'right' | 'bottom' | 'left'
}

/** Icon-only actions always own an accessible name and shared tooltip. */
export const IconButton = React.forwardRef<HTMLButtonElement, IconButtonProps>(
  (
    {
      label,
      surface,
      className,
      tooltip = label,
      tooltipSide,
      variant = 'icon',
      size = 'md',
      children,
      ...props
    },
    ref,
  ) => {
    const button = (
      <Button
        ref={ref}
        type="button"
        variant={variant}
        size={SIZE[size]}
        className={cn(
          surface &&
            'text-picture-ink hover:text-picture-ink hover:bg-picture-ink/10',
          className,
        )}
        data-icon-button=""
        aria-label={props['aria-label'] ?? label}
        {...props}
      >
        {children}
      </Button>
    )

    if (tooltip === false) return button
    return (
      <Tooltip>
        <TooltipTrigger render={button} />
        <TooltipContent side={tooltipSide ?? 'bottom'}>
          {tooltip}
        </TooltipContent>
      </Tooltip>
    )
  },
)
IconButton.displayName = 'IconButton'
