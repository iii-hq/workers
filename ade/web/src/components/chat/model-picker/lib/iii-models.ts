/**
 * iii's models in the shape the picker reads, and what was chosen for one: in
 * the two fields every chat has (`thinkingLevel`, `speed`), and in
 * `modelOptions` for all a model lists beside them.
 */

import { levelNote } from '@/lib/level-notes'
import type { ConnectionKind } from '@/lib/provider-connection'
import {
  CATALOG_MODEL_KEY_SEP,
  DEFAULT_SPEED,
  type ModelId,
  type ModelOption,
  SPEED_FAST,
  type SpeedLevel,
  THINKING_LEVELS,
  THINKING_OFF,
  type ThinkingLevel,
} from '@/types/chat'
import {
  formatModelLabel,
  modelNameFromId,
  providerForModel,
  providerName,
} from '../../model-picker-presentation'
import { toggledSpeed } from '../../speed'
import type { ModelEsque } from '../providerIconUtils'
import { agentModelNames, makerOf } from './makers'
import { selectableProviderOptionChoices } from './model-options'
import { serviceTierSpeed } from './model-traits'
import type {
  ProviderOptionChoice,
  ProviderOptionDescriptor,
  ProviderOptionSelection,
} from './types'

const DEFAULT = 'default'
const EFFORT = 'effort'
const FAST_MODE = 'fastMode'
const SERVICE_TIER = 'serviceTier'
/** The levels known by name, least to most. */
export const EFFORT_ORDER = [
  'none',
  'minimal',
  'low',
  'medium',
  'high',
  'xhigh',
  'max',
  'ultra',
]

/** A level's name: `Default`, `High`, `Extra High`; a new one's from its id. */
export const choiceLabel = (id: string) =>
  id === 'xhigh'
    ? 'Extra High'
    : id
        .split(/[-_ ]+/)
        .map((word) => word.charAt(0).toUpperCase() + word.slice(1))
        .join(' ')

/**
 * The model's own order, whatever levels it has. Only a list whose known
 * levels don't rise is sorted (OpenRouter sends `max, high, low`), with those
 * nobody knows after them.
 */
function inEffortOrder<T extends { effort: string }>(levels: T[]): T[] {
  const known = levels
    .map(({ effort }) => EFFORT_ORDER.indexOf(effort))
    .filter((rank) => rank >= 0)
  if (known.every((rank, at) => at === 0 || known[at - 1] <= rank))
    return levels
  const rank = ({ effort }: T) => {
    const at = EFFORT_ORDER.indexOf(effort)
    return at < 0 ? EFFORT_ORDER.length : at
  }
  return [...levels].sort((a, b) => rank(a) - rank(b))
}

/** The effort of a row that only has the older fields. */
function effortFromFields(option: ModelOption): ProviderOptionDescriptor[] {
  const listed =
    option.reasoningEfforts ??
    (option.supportsThinking
      ? THINKING_LEVELS.map((effort) => ({ effort, description: undefined }))
      : [])
  const levels = inEffortOrder(
    listed.filter(
      ({ effort }) =>
        effort !== DEFAULT &&
        effort !== THINKING_OFF &&
        // Off says the same, in the words every provider understands.
        !(effort === 'none' && option.supportsThinkingOff),
    ),
  )
  if (levels.length === 0) return []
  const own = levels.find((level) => 'default' in level && level.default)
  const options: ProviderOptionChoice[] = [
    {
      id: DEFAULT,
      label: own ? `Default (${choiceLabel(own.effort)})` : 'Default',
      description: 'What the model does by itself',
      isDefault: true,
    },
    ...(option.supportsThinkingOff
      ? [{ id: THINKING_OFF, label: 'Off', description: 'No reasoning' }]
      : []),
    ...levels.map(({ effort, description }) => ({
      id: effort,
      label: choiceLabel(effort),
      ...(description ? { description } : {}),
    })),
  ]
  return [
    {
      id: EFFORT,
      label: 'Reasoning',
      type: 'select',
      role: 'reasoning',
      options,
    },
  ]
}

function speedFromFields({
  speeds = [],
}: ModelOption): ProviderOptionDescriptor[] {
  if (speeds.length === 0) return []
  if (speeds.length === 1 && speeds[0].speed === SPEED_FAST)
    return [
      {
        id: FAST_MODE,
        label: 'Fast Mode',
        type: 'boolean',
        ...(speeds[0].description
          ? { description: speeds[0].description }
          : {}),
      },
    ]
  return [
    {
      id: SERVICE_TIER,
      label: 'Speed',
      type: 'select',
      options: [
        { id: DEFAULT, label: 'Standard', isDefault: true },
        ...speeds.map(({ speed, description }) => ({
          id: speed,
          label: choiceLabel(speed),
          ...(description ? { description } : {}),
        })),
      ],
    },
  ]
}

/** What can be chosen for a model: its own list, else what the older fields say. */
export function optionDescriptorsOf(
  option: ModelOption,
): ReadonlyArray<ProviderOptionDescriptor> {
  return (
    option.optionDescriptors ?? [
      ...effortFromFields(option),
      ...speedFromFields(option),
    ]
  )
}

/**
 * A harness's models for the picker. The provider is named only where the same
 * model comes from two of them. The chat's own model stays, marked as
 * unavailable, while its provider is away; not while the list is being read.
 */
export function pickerModels(
  options: ReadonlyArray<ModelOption>,
  input: {
    providerName: (providerId: string) => string
    paidBy?: (providerId: string) => ConnectionKind
    providerIcon?: (providerId: string) => string | undefined
    /** An agent that runs several makers' models: named by those, it is one provider itself. */
    byMaker?: boolean
    current?: ModelId | null
    loading?: boolean
  },
): ModelEsque[] {
  const names = input.byMaker
    ? agentModelNames(options)
    : options.map((option) => formatModelLabel(option.label))
  const models = options.map((option, index): ModelEsque => {
    const name = names[index]
    const provider = providerForModel(option.id)
    const maker = input.byMaker ? makerOf(option) : null
    const twice = names.indexOf(name) !== names.lastIndexOf(name)
    return {
      slug: option.id,
      name,
      ...(twice && provider
        ? { subProvider: input.providerName(provider) }
        : {}),
      // An id without a provider is the agent's own: nobody else serves it.
      ...(provider && option.id.includes(CATALOG_MODEL_KEY_SEP)
        ? {
            provider: maker
              ? (providerName(maker) ?? maker)
              : input.providerName(provider),
            ...(maker
              ? { maker }
              : { providerIcon: input.providerIcon?.(provider) }),
            paidBy: input.paidBy?.(provider),
          }
        : {}),
      ...(option.older ? { isLegacy: true } : {}),
      capabilities: { optionDescriptors: optionDescriptorsOf(option) },
    }
  })
  const { current } = input
  if (
    !current ||
    input.loading ||
    options.some((option) => option.id === current)
  )
    return models
  return [
    { slug: current, name: modelNameFromId(current), isUnavailable: true },
    ...models,
  ]
}

const isSpeed = (id: string) => id === FAST_MODE || id === SERVICE_TIER

/** The model's effort, which every chat has a field for. */
export const isEffort = ({ id }: ProviderOptionDescriptor) => id === EFFORT

/**
 * The model's speed, where the chat's field keeps it: only for a row with
 * `speeds`. An agent that lists Fast as an option has a setting of its own for
 * it, which a chat nobody changed leaves alone, so there it is kept like any
 * other option: absent until someone chose.
 */
export const isSpeedField =
  ({ speeds }: ModelOption) =>
  ({ id }: ProviderOptionDescriptor) =>
    isSpeed(id) && (speeds?.length ?? 0) > 0

/** What a chat keeps for its model. */
export interface ChosenOptions {
  thinkingLevel: ThinkingLevel
  speed: SpeedLevel
  modelOptions?: ReadonlyArray<ProviderOptionSelection>
}

/** All that was chosen for the model, as choices of its list. */
export function chosenOptions(
  option: ModelOption,
  { thinkingLevel, speed, modelOptions = [] }: ChosenOptions,
): ProviderOptionSelection[] {
  const speedField = isSpeedField(option)
  const descriptors = optionDescriptorsOf(option)
  const inField = new Set([
    EFFORT,
    ...descriptors.filter(speedField).map(({ id }) => id),
  ])
  return [
    ...descriptors.flatMap((descriptor): ProviderOptionSelection[] => {
      const { id } = descriptor
      if (isEffort(descriptor)) {
        const level = effortOn(descriptors, thinkingLevel)
        return level === DEFAULT ? [] : [{ id, value: level }]
      }
      if (!speedField(descriptor)) return []
      if (descriptor.type === 'boolean')
        return [{ id, value: speed === SPEED_FAST }]
      return speed !== DEFAULT_SPEED &&
        descriptor.options.some((one) => one.id === speed)
        ? [{ id, value: speed }]
        : []
    }),
    ...modelOptions.filter(({ id }) => !inField.has(id)),
  ]
}

/** The level where the model has it, else its own. */
export function effortOn(
  descriptors: ReadonlyArray<ProviderOptionDescriptor>,
  wanted: ThinkingLevel,
): ThinkingLevel {
  const levels = levelsOf(descriptors)
  if (levels.some(({ id }) => id === wanted)) return wanted
  // A chat from when both were offered.
  return wanted === 'none' && levels.some(({ id }) => id === THINKING_OFF)
    ? THINKING_OFF
    : DEFAULT
}

const levelsOf = (descriptors: ReadonlyArray<ProviderOptionDescriptor>) => {
  const effort = descriptors.find(isEffort)
  // Without those that are words in a prompt, which the picker leaves out too.
  return effort?.type === 'select'
    ? selectableProviderOptionChoices(effort)
    : []
}

/**
 * What ⌘⇧/ goes to: the model's next level, round and round. Not to one that
 * comes with a note, which only the open picker shows.
 */
export function nextEffort(
  option: ModelOption | undefined,
  level: ThinkingLevel,
): ThinkingLevel | null {
  if (!option) return null
  const descriptors = optionDescriptorsOf(option)
  const levels = levelsOf(descriptors).filter(({ id }) => !levelNote(id))
  if (levels.length < 2) return null
  const now = effortOn(descriptors, level)
  // Nothing chosen: what the row says is in use, else the model's default.
  const inUse = descriptors.find(isEffort)?.currentValue
  const from =
    (now === DEFAULT && levels.find(({ id }) => id === inUse)) ||
    levels.find(({ id }) => id === now) ||
    (now === DEFAULT && levels.find(({ isDefault }) => isDefault))
  const at = from ? levels.indexOf(from) : -1
  return levels[(at + 1) % levels.length].id
}

/**
 * The level above (1) or below (-1), round at the ends as T3 Code does it.
 * Default counts as the level it stands for and is no step itself; where
 * nobody knows that level, the first step goes to the middle. A level with a
 * note is left as from its place in the list, and never gone to.
 */
export function steppedEffort(
  option: ModelOption | undefined,
  level: ThinkingLevel,
  step: 1 | -1,
): ThinkingLevel | null {
  if (!option) return null
  const descriptors = optionDescriptorsOf(option)
  const levels = levelsOf(descriptors)
    .map(({ id }) => id)
    .filter((id) => id !== DEFAULT)
  const chosen = effortOn(descriptors, level)
  const at = levels.indexOf(
    chosen === DEFAULT ? (ownEffort(option, descriptors) ?? '') : chosen,
  )
  const reachable = (id: ThinkingLevel) => !levelNote(id)
  if (at < 0) {
    const all = levels.filter(reachable)
    return all.includes('medium')
      ? 'medium'
      : (all[Math.floor(all.length / 2)] ?? null)
  }
  const onward = [...levels.slice(at + 1), ...levels.slice(0, at)]
  return (step > 0 ? onward : onward.reverse()).find(reachable) ?? null
}

/** The level a chat without a choice runs at, where the model's row says it. */
const ownEffort = (
  option: ModelOption,
  descriptors: ReadonlyArray<ProviderOptionDescriptor>,
): string | undefined => {
  const inUse = descriptors.find(isEffort)?.currentValue
  return typeof inUse === 'string' && inUse !== DEFAULT
    ? inUse
    : (option.reasoningEfforts?.find((one) => one.default)?.effort ??
        levelsOf(descriptors).find((one) => one.isDefault && one.id !== DEFAULT)
          ?.id)
}

/** The model lists this level by name. */
export const hasEffort = (option: ModelOption, level: ThinkingLevel) =>
  levelsOf(optionDescriptorsOf(option)).some(({ id }) => id === level)

/** A chosen speed as the chat's field has it. */
export const speedOf = ({ value }: ProviderOptionSelection): SpeedLevel =>
  value === true
    ? SPEED_FAST
    : typeof value === 'string' && value !== DEFAULT
      ? value
      : DEFAULT_SPEED

/** The chat's options with these changed, and every other as it was. */
export const withOptions = (
  kept: ReadonlyArray<ProviderOptionSelection>,
  changed: ReadonlyArray<ProviderOptionSelection>,
): ProviderOptionSelection[] => [
  ...kept.filter(({ id }) => !changed.some((one) => one.id === id)),
  ...changed,
]

/** What ⌘⇧E changes for this model; null when it has no Fast. */
export function toggledFast(
  option: ModelOption | undefined,
  { speed, modelOptions = [] }: Omit<ChosenOptions, 'thinkingLevel'>,
): { speed: SpeedLevel } | { modelOptions: ProviderOptionSelection[] } | null {
  const inField = toggledSpeed(option, speed)
  if (!option || inField) return inField ? { speed: inField } : null
  const now = (id: string) => modelOptions.find((one) => one.id === id)?.value
  const flip = (id: string, value: string | boolean) => ({
    modelOptions: withOptions(modelOptions, [{ id, value }]),
  })
  const descriptors = optionDescriptorsOf(option)
  const fast = descriptors.find(({ id }) => id === FAST_MODE)
  if (fast?.type === 'boolean')
    return flip(FAST_MODE, (now(FAST_MODE) ?? fast.currentValue) !== true)
  // The same as a list of speeds.
  const tier = descriptors.find(({ id }) => id === SERVICE_TIER)
  if (tier?.type !== 'select') return null
  const faster = tier.options.find((one) => serviceTierSpeed(one) === 'fast')
  const own = tier.options.find((one) => one.isDefault)
  const normal =
    tier.options.find((one) => one.id === DEFAULT) ??
    (own !== faster ? own : undefined) ??
    tier.options.find((one) => serviceTierSpeed(one) === null)
  if (!faster || !normal) return null
  const on = (now(SERVICE_TIER) ?? tier.currentValue ?? own?.id) === faster.id
  return flip(SERVICE_TIER, on ? normal.id : faster.id)
}
