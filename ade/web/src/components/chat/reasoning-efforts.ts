import {
  type ModelOption,
  type ReasoningEffortOption,
  THINKING_LEVELS,
  THINKING_OFF,
  type ThinkingLevel,
} from '@/types/chat'

/** The chord the composer listens for: the next level of the model. */
export const CYCLE_EFFORT_BINDING = 'Mod+Shift+/'

const DEFAULT_EFFORT: ReasoningEffortOption = {
  effort: 'default',
  description: 'use the model default',
}

/** Default, with the level it stands for where the catalog knows it. */
function defaultOptionFor(model: ModelOption): ReasoningEffortOption {
  const own = model.reasoningEfforts?.find((option) => option.default)
  if (!own) return DEFAULT_EFFORT
  return {
    ...DEFAULT_EFFORT,
    label: `default (${own.effort})`,
    description: `use the model default, ${own.effort}`,
  }
}

/**
 * The Off entry sits right after Default. `supportsThinkingOff` true offers
 * it, `false` hides it (the model always reasons or the provider has no
 * switch), unknown shows it disabled so the gap is visible, not silent.
 */
function offOptionFor(model: ModelOption): ReasoningEffortOption[] {
  if (model.supportsThinkingOff === false) return []
  return [
    {
      effort: THINKING_OFF,
      description:
        model.supportsThinkingOff === true
          ? 'no reasoning'
          : 'not confirmed for this model',
      disabled: model.supportsThinkingOff !== true,
    },
  ]
}

export function effortOptionsFor(
  model: ModelOption | undefined,
): ReasoningEffortOption[] {
  if (!model) return []
  if (model.reasoningEfforts && model.reasoningEfforts.length > 0) {
    return [
      defaultOptionFor(model),
      ...offOptionFor(model),
      ...inEffortOrder(
        model.reasoningEfforts.filter(
          (option) =>
            option.effort !== 'default' && option.effort !== THINKING_OFF,
        ),
      ),
    ]
  }
  if (!model.supportsThinking) return []
  return [
    DEFAULT_EFFORT,
    ...offOptionFor(model),
    ...THINKING_LEVELS.filter((effort) => effort !== 'default').map(
      (effort) => ({ effort }),
    ),
  ]
}

/** Effort levels from least to most, whatever order a provider lists them in. */
const EFFORT_RANK: readonly string[] = [
  'none',
  'minimal',
  'low',
  'medium',
  'high',
  'xhigh',
  'max',
]

/**
 * A scale reads left to right, least to most. Providers list their levels in
 * their own order (OpenRouter sends `max, high, low`), so the slider sorts
 * them; a level it does not know keeps its place after the known ones.
 */
export function inEffortOrder(
  options: readonly ReasoningEffortOption[],
): ReasoningEffortOption[] {
  const rank = (effort: string) => {
    const at = EFFORT_RANK.indexOf(effort)
    return at < 0 ? EFFORT_RANK.length : at
  }
  return options
    .map((option, index) => ({ option, index }))
    .sort(
      (a, b) =>
        rank(a.option.effort) - rank(b.option.effort) || a.index - b.index,
    )
    .map(({ option }) => option)
}

/** Whether a model can be run at `effort`. */
export function effortSupported(
  options: ReasoningEffortOption[],
  effort: ThinkingLevel,
): boolean {
  return options.some((option) => option.effort === effort && !option.disabled)
}
