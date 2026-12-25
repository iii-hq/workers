import { useId } from 'react'
import { Switch } from '@/components/shadcn/switch'
import { formatBinding } from '@/lib/keybindings/bindings'
import { cn } from '@/lib/utils'
import {
  SPEED_FAST,
  SPEED_STANDARD,
  type SpeedLevel,
  type SpeedOption,
} from '@/types/chat'
import { TOGGLE_FAST_BINDING } from './speed'

export {
  effectiveSpeed,
  speedOptionsFor,
  TOGGLE_FAST_BINDING,
  toggledSpeed,
} from './speed'

/** `Fast` for the trigger and announcements; empty at standard. */
export function speedLabel(speed: SpeedLevel): string {
  if (speed === SPEED_STANDARD) return ''
  return speed.charAt(0).toUpperCase() + speed.slice(1)
}

interface SpeedControlProps {
  /** The selected model's tiers (`speedOptionsFor`); renders nothing without Fast. */
  speeds: SpeedOption[]
  value: SpeedLevel
  onChange: (next: SpeedLevel) => void
  disabled?: boolean
  className?: string
}

/**
 * Fast for the selected model, beside reasoning effort: one row with the
 * chord and a switch. On, the request takes the provider's high-priority
 * inference route; what that trades, in the provider's words, is the row's
 * description for hover and assistive tech.
 */
export function SpeedControl({
  speeds,
  value,
  onChange,
  disabled,
  className,
}: SpeedControlProps) {
  const id = useId()
  const fast = speeds.find((option) => option.speed === SPEED_FAST)
  if (!fast) return null
  const on = value === SPEED_FAST
  const description = [
    'Prioritizes response speed.',
    fast.description ? `${fast.description.replace(/\.$/, '')}.` : '',
  ]
    .filter(Boolean)
    .join(' ')
  return (
    <div
      data-speed-control
      title={description}
      className={cn(
        'flex min-h-8 items-center justify-between gap-3 font-inter',
        disabled && 'pointer-events-none opacity-40',
        className,
      )}
    >
      <label htmlFor={id} className="text-sm font-medium text-ink">
        Fast
      </label>
      <span className="flex items-center gap-3">
        <span
          aria-hidden
          data-speed-shortcut
          className="text-sm tracking-wide text-ink-faint"
        >
          {formatBinding(TOGGLE_FAST_BINDING).join('')}
        </span>
        <Switch
          id={id}
          checked={on}
          disabled={disabled}
          aria-description={description}
          onCheckedChange={(checked) =>
            onChange(checked ? SPEED_FAST : SPEED_STANDARD)
          }
        />
      </span>
    </div>
  )
}
