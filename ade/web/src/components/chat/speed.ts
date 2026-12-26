import {
  type ModelOption,
  SPEED_FAST,
  SPEED_STANDARD,
  type SpeedLevel,
  type SpeedOption,
} from '@/types/chat'

/** The chord the composer listens for: the next level of the model. */
export const CYCLE_EFFORT_BINDING = 'Mod+Shift+/'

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
