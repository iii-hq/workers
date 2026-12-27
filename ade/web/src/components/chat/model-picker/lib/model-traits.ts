/**
 * How a model's options read as a whole: which one is the reasoning, and what
 * the trigger says about them.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import {
  buildProviderOptionSelectionsFromDescriptors,
  getProviderOptionCurrentLabel,
  getProviderOptionCurrentValue,
  isClaudeUltrathinkPrompt,
} from './model-options'
import type {
  ModelSelection,
  ProviderOptionChoice,
  ProviderOptionDescriptor,
} from './types'

const REASONING_EFFORT_OPTION_IDS: ReadonlyArray<string> = [
  'reasoningEffort',
  'effort',
  'reasoning',
  'variant',
  'reasoning_effort',
  'thinking_level',
  'thought_level',
  'thinking',
]

/** The model's reasoning control: a known effort id, or a select its agent marked as reasoning. */
export function isReasoningControl(
  descriptor: ProviderOptionDescriptor,
): boolean {
  return (
    (descriptor.type === 'select' && descriptor.role === 'reasoning') ||
    REASONING_EFFORT_OPTION_IDS.includes(descriptor.id)
  )
}

export function isReasoningSelect(
  descriptor: ProviderOptionDescriptor,
): descriptor is Extract<ProviderOptionDescriptor, { type: 'select' }> {
  return descriptor.type === 'select' && isReasoningControl(descriptor)
}

/** The reasoning, wherever it stands in the list, else the first select. */
export const primarySelect = (
  descriptors: ReadonlyArray<ProviderOptionDescriptor>,
) =>
  descriptors.find(isReasoningSelect) ??
  descriptors.find((descriptor) => descriptor.type === 'select') ??
  null

export function replaceDescriptorCurrentValue(
  descriptors: ReadonlyArray<ProviderOptionDescriptor>,
  descriptorId: string,
  currentValue: string | boolean | undefined,
): ReadonlyArray<ProviderOptionDescriptor> {
  return descriptors.map((descriptor) =>
    descriptor.id !== descriptorId
      ? descriptor
      : descriptor.type === 'boolean'
        ? {
            ...descriptor,
            ...(typeof currentValue === 'boolean' ? { currentValue } : {}),
          }
        : {
            ...descriptor,
            ...(typeof currentValue === 'string' ? { currentValue } : {}),
          },
  )
}

export function getDescriptorStringValue(
  descriptor: Extract<ProviderOptionDescriptor, { type: 'select' }> | null,
  selection?: ModelSelection | null,
  reportedSelection?: ModelSelection | null,
): string | null {
  if (!descriptor) {
    return null
  }
  const value = getProviderOptionCurrentValue(
    descriptor,
    selection,
    reportedSelection,
  )
  return typeof value === 'string' ? value : null
}

export function getPromptControlledTraits(
  descriptors: ReadonlyArray<ProviderOptionDescriptor>,
  prompt: string,
  allowPromptInjectedEffort = true,
) {
  const primarySelectDescriptor = primarySelect(descriptors)
  const ultrathinkPromptControlled =
    allowPromptInjectedEffort &&
    (primarySelectDescriptor?.promptInjectedValues?.length ?? 0) > 0 &&
    isClaudeUltrathinkPrompt(prompt)
  const ultrathinkInBodyText =
    ultrathinkPromptControlled &&
    isClaudeUltrathinkPrompt(prompt.replace(/^Ultrathink:\s*/i, ''))
  return {
    primarySelectDescriptor,
    ultrathinkPromptControlled,
    ultrathinkInBodyText,
  }
}

export function getTraitSelectChange(
  selected: ReturnType<typeof getPromptControlledTraits> & {
    descriptors: ReadonlyArray<ProviderOptionDescriptor>
  },
  descriptor: Extract<ProviderOptionDescriptor, { type: 'select' }>,
  prompt: string,
  value: string,
) {
  if (!value || descriptor.promptInjectedValues?.includes(value)) return null
  const isPrimary = descriptor.id === selected.primarySelectDescriptor?.id
  if (isPrimary && selected.ultrathinkInBodyText) return null
  return {
    prompt:
      isPrimary && selected.ultrathinkPromptControlled
        ? prompt.replace(/^Ultrathink:\s*/i, '')
        : prompt,
    modelOptions: buildProviderOptionSelectionsFromDescriptors(
      replaceDescriptorCurrentValue(selected.descriptors, descriptor.id, value),
    ),
  }
}

/** Custom model presets store translated labels. Providers can also give a named tier their own id. */
export function serviceTierSpeed(
  option: ProviderOptionChoice | undefined,
): 'fast' | 'ultrafast' | null {
  if (!option || option.id === 'default') return null
  if (option.id === 'ultrafast') return 'ultrafast'
  if (option.id === 'fast' || option.id === 'priority') return 'fast'
  return option.label === 'Fast'
    ? 'fast'
    : option.label === 'Ultrafast'
      ? 'ultrafast'
      : null
}

export function buildTraitsTriggerDisplay(input: {
  descriptors: ReadonlyArray<ProviderOptionDescriptor>
  primarySelectDescriptorId: string | null
  ultrathinkPromptControlled: boolean
  modelSelection?: ModelSelection | null
  reportedModelSelection?: ModelSelection | null | undefined
}): {
  label: string
  speedIcon: 'fast' | 'ultrafast' | null
  ultracode: boolean
} {
  let speedIcon: 'fast' | 'ultrafast' | null = null
  let speedLabel: string | null = null
  let reasoningLabelIndex = -1
  let ultracodeLabelIndex = -1
  const labels: Array<string> = []
  for (const descriptor of input.descriptors) {
    if (descriptor.id === 'fastMode' && descriptor.type === 'boolean') {
      // A model may list this beside its tiers: the faster of the two counts.
      if (descriptor.currentValue === true && !speedIcon) {
        speedIcon = 'fast'
        speedLabel = 'Fast'
      } else speedLabel ??= 'Normal'
      continue
    }
    if (descriptor.id === 'ultracode' && descriptor.type === 'boolean') {
      if (descriptor.currentValue === true) {
        ultracodeLabelIndex = labels.length
        labels.push(descriptor.label)
      }
      continue
    }
    if (descriptor.id === 'serviceTier' && descriptor.type === 'select') {
      const currentValue = getProviderOptionCurrentValue(descriptor)
      const choice = descriptor.options.find(({ id }) => id === currentValue)
      const speed = serviceTierSpeed(choice)
      if (
        speed ||
        (currentValue === 'default' &&
          descriptor.options.some(serviceTierSpeed))
      ) {
        if (speed) {
          speedIcon = speed
          speedLabel = choice?.label ?? 'Normal'
        } else speedLabel ??= choice?.label ?? 'Normal'
        continue
      }
    }
    const label =
      input.ultrathinkPromptControlled &&
      descriptor.id === input.primarySelectDescriptorId
        ? 'Ultrathink'
        : descriptor.type === 'boolean'
          ? descriptor.currentValue === true
            ? `${descriptor.label} On`
            : `${descriptor.label} Off`
          : (getProviderOptionCurrentLabel(
              descriptor,
              input.modelSelection,
              input.reportedModelSelection,
            ) ?? (descriptor.id === 'thinking' ? descriptor.label : null))
    if (typeof label === 'string' && label.length > 0) {
      if (reasoningLabelIndex === -1 && isReasoningSelect(descriptor)) {
        reasoningLabelIndex = labels.length
      }
      labels.push(label)
    }
  }

  const ultracode = ultracodeLabelIndex >= 0
  if (labels.length === 0 && speedLabel !== null) {
    return { label: speedLabel, speedIcon, ultracode }
  }
  if (speedIcon && speedLabel) {
    if (reasoningLabelIndex >= 0) {
      labels[reasoningLabelIndex] =
        `${labels[reasoningLabelIndex]} ${speedLabel}`
    } else {
      labels.push(speedLabel)
    }
  }
  return { label: labels.join(' · '), speedIcon, ultracode }
}
