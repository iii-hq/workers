import { useId } from 'react'
import { Switch } from '@/components/shadcn/switch'
import { formatBinding } from '@/lib/keybindings/bindings'
import { cn } from '@/lib/utils'
import {
  type ModelOption,
  SPEED_FAST,
  SPEED_STANDARD,
  type SpeedLevel,
  type SpeedOption,
} from '@/types/chat'

/** Toggles Fast from anywhere in the composer, like the effort chord. */
export const TOGGLE_FAST_BINDING = 'Mod+Shift+E'

/** The faster tiers a model advertises; empty = standard only. */
export function speedOptionsFor(model: ModelOption | undefined): SpeedOption[] {
  return model?.speeds ?? []
}

/**
 * The speed a send actually asks for: the chosen tier when the model offers
 * it, else standard. A chat keeps its choice across a switch to a model
 * without the tier and picks it back up on a model that has it.
 */
export function effectiveSpeed(
  model: ModelOption | undefined,
  speed: SpeedLevel | undefined,
): SpeedLevel {
  if (!speed || speed === SPEED_STANDARD) return SPEED_STANDARD
  return speedOptionsFor(model).some((option) => option.speed === speed)
    ? speed
    : SPEED_STANDARD
}

/** The speed the toggle chord lands on, or `null` when the model has no Fast. */
export function toggledSpeed(
  model: ModelOption | undefined,
  speed: SpeedLevel | undefined,
): SpeedLevel | null {
  if (!speedOptionsFor(model).some((option) => option.speed === SPEED_FAST))
    return null
  return effectiveSpeed(model, speed) === SPEED_FAST
    ? SPEED_STANDARD
    : SPEED_FAST
}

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
        disabled && 'pointer-events-none',
        className,
      )}
    >
      {/* The switch dims itself. */}
      <label
        htmlFor={id}
        className={cn('text-sm font-medium text-ink', disabled && 'opacity-50')}
      >
        Fast
      </label>
      <span className="flex items-center gap-3">
        <span
          aria-hidden
          data-speed-shortcut
          className={cn(
            'text-sm tracking-wide text-ink-faint',
            disabled && 'opacity-50',
          )}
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
