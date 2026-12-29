import {
  type ModelOption,
  SPEED_FAST,
  SPEED_STANDARD,
  type SpeedLevel,
  type SpeedOption,
} from '@/types/chat'

/** The chord the composer listens for: the next level of the model. */
export const CYCLE_EFFORT_BINDING = 'Mod+Shift+/'

/**
 * T3 Code's two chords for the effort: Ctrl+Shift+. is a step up,
 * Ctrl+Shift+, a step down, with Control on a Mac too. Told apart by hand,
 * because layouts move these two keys: French AZERTY types `.` on
 * Shift+Comma, Dvorak has `<` and `>` on letter keys, and V and W, which mean
 * something else, where these two are.
 */
export function effortStep(
  event: Pick<
    KeyboardEvent,
    'key' | 'code' | 'ctrlKey' | 'shiftKey' | 'altKey' | 'metaKey'
  >,
): 1 | -1 | null {
  if (!event.ctrlKey || !event.shiftKey || event.altKey || event.metaKey)
    return null
  if (/^[a-z]$/i.test(event.key)) return null
  if (event.code === 'Comma') return -1
  if (event.code === 'Period') return 1
  if (!event.code.startsWith('Key')) return null
  return event.key === '<' ? -1 : event.key === '>' ? 1 : null
}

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
