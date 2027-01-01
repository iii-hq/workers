import { Zap } from '@iii-workers/icons'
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
 * chord, what it trades in the provider's words, and a switch. On, the
 * request takes the provider's high-priority inference route.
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
        'flex min-h-11 items-center justify-between gap-3 font-inter pointer-fine:min-h-8',
        disabled && 'pointer-events-none',
        className,
      )}
    >
      {/* The switch dims itself. */}
      <span
        className={cn(
          'flex min-w-0 flex-1 flex-col text-sm',
          disabled && 'opacity-50',
        )}
      >
        <span className="flex items-center gap-1.5">
          <Zap
            aria-hidden
            className={cn(
              'size-4 shrink-0',
              on ? 'text-ink' : 'text-ink-faint',
            )}
          />
          <label htmlFor={id} className="font-medium text-ink">
            Fast
          </label>
          {/* No chord where there is no keyboard. */}
          <span
            aria-hidden
            data-speed-shortcut
            className="ml-1 tracking-wide text-ink-faint pointer-coarse:hidden"
          >
            {formatBinding(TOGGLE_FAST_BINDING).join('')}
          </span>
        </span>
        {fast.description ? (
          <span aria-hidden className="text-body text-ink-faint">
            {fast.description.replace(/\.$/, '')}.
          </span>
        ) : null}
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
    </div>
  )
}
