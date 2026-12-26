/**
 * A model's options: what is chosen, shown and sent.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import type {
  ModelCapabilities,
  ModelSelection,
  ProviderOptionDescriptor,
  ProviderOptionSelection,
} from './types'

function getRawSelectionValueById(
  selections: ReadonlyArray<ProviderOptionSelection> | null | undefined,
  id: string,
): string | boolean | undefined {
  const selection = selections?.find((candidate) => candidate.id === id)
  return selection?.value
}

function resolveDescriptorChoiceValue(
  descriptor: Extract<ProviderOptionDescriptor, { type: 'select' }>,
  raw: string | null | undefined,
): string | undefined {
  const trimmed = trimOrNull(raw)
  if (!trimmed) {
    return (
      descriptor.currentValue ??
      descriptor.options.find((option) => option.isDefault)?.id
    )
  }
  if (descriptor.options.length === 0) {
    return trimmed
  }
  if (
    descriptor.promptInjectedValues?.includes(trimmed) &&
    descriptor.options.some((option) => option.id === trimmed)
  ) {
    return descriptor.options.find((option) => option.isDefault)?.id
  }
  if (descriptor.options.some((option) => option.id === trimmed)) {
    return trimmed
  }
  return (
    descriptor.currentValue ??
    descriptor.options.find((option) => option.isDefault)?.id
  )
}

// Prompt-injected levels such as Ultrathink still work when typed, but pickers and agents' option
// lists do not offer them.
export function selectableProviderOptionChoices(
  descriptor: Extract<ProviderOptionDescriptor, { type: 'select' }>,
) {
  return descriptor.options.filter(
    (option) => !descriptor.promptInjectedValues?.includes(option.id),
  )
}

function cloneDescriptor(
  descriptor: ProviderOptionDescriptor,
): ProviderOptionDescriptor {
  return descriptor.type === 'select'
    ? {
        ...descriptor,
        options: [...descriptor.options],
        ...(descriptor.promptInjectedValues
          ? { promptInjectedValues: [...descriptor.promptInjectedValues] }
          : {}),
      }
    : { ...descriptor }
}

function withDescriptorCurrentValue(
  descriptor: ProviderOptionDescriptor,
  rawCurrentValue: string | boolean | undefined,
): ProviderOptionDescriptor {
  if (descriptor.type === 'boolean') {
    if (typeof rawCurrentValue === 'boolean') {
      return {
        ...descriptor,
        currentValue: rawCurrentValue,
      }
    }
    return descriptor
  }
  const currentValue =
    typeof rawCurrentValue === 'string'
      ? resolveDescriptorChoiceValue(descriptor, rawCurrentValue)
      : resolveDescriptorChoiceValue(descriptor, descriptor.currentValue)
  if (!currentValue) {
    const { currentValue: _unusedCurrentValue, ...rest } = descriptor
    return rest
  }
  return {
    ...descriptor,
    currentValue,
  }
}

// Ultracode was a Claude effort level before it became its own toggle; that level ran at xhigh.
export function withLegacyUltracodeEffort<
  Selections extends ReadonlyArray<ProviderOptionSelection> | null | undefined,
>(
  descriptors: ReadonlyArray<ProviderOptionDescriptor> | null | undefined,
  selections: Selections,
): Selections | Array<ProviderOptionSelection> {
  if (
    getRawSelectionValueById(selections, 'effort') !== 'ultracode' ||
    !descriptors?.some(
      (descriptor) =>
        descriptor.id === 'ultracode' && descriptor.type === 'boolean',
    )
  ) {
    return selections
  }
  return [
    ...(selections ?? []).map((selection) =>
      selection.id === 'effort' && selection.value === 'ultracode'
        ? { id: 'effort', value: 'xhigh' }
        : selection,
    ),
    ...(getRawSelectionValueById(selections, 'ultracode') === undefined
      ? [{ id: 'ultracode', value: true }]
      : []),
  ]
}

export function getProviderOptionDescriptors(input: {
  caps: ModelCapabilities
  selections?: ReadonlyArray<ProviderOptionSelection> | null | undefined
}): ReadonlyArray<ProviderOptionDescriptor> {
  const { caps } = input
  const baseDescriptors = (caps.optionDescriptors ?? []).map(cloneDescriptor)
  const selections = withLegacyUltracodeEffort(
    baseDescriptors,
    input.selections,
  )

  return baseDescriptors.map((descriptor) =>
    withDescriptorCurrentValue(
      descriptor,
      getRawSelectionValueById(selections, descriptor.id) ??
        descriptor.currentValue,
    ),
  )
}

function getReportedOptionValue(
  id: string,
  selection?: ModelSelection | null,
  reportedSelection?: ModelSelection | null,
) {
  if (
    !selection ||
    !reportedSelection ||
    selection.instanceId !== reportedSelection.instanceId ||
    selection.model !== reportedSelection.model ||
    selection.options?.some((option) => option.id === id)
  )
    return undefined
  return getRawSelectionValueById(reportedSelection.options, id)
}

/** The variant choice that sends no variant; distinct from any variant name a provider defines. */
export const DEFAULT_VARIANT_CHOICE_ID = 'variant:default'

export function getProviderOptionCurrentValue(
  descriptor: ProviderOptionDescriptor | null | undefined,
  selection?: ModelSelection | null,
  reportedSelection?: ModelSelection | null,
): string | boolean | undefined {
  if (!descriptor) {
    return undefined
  }
  const hasExplicitOption = selection?.options?.some(
    (option) => option.id === descriptor.id,
  )
  // Reported values are display-only; callers that build dispatch options omit this context.
  const reportedValue = getReportedOptionValue(
    descriptor.id,
    selection,
    reportedSelection,
  )
  if (reportedValue !== undefined) return reportedValue
  // Without an explicit variant none is sent, which is exactly the catalog's Default choice.
  if (
    descriptor.type === 'select' &&
    descriptor.id === 'variant' &&
    selection &&
    !hasExplicitOption &&
    descriptor.options.some((option) => option.id === DEFAULT_VARIANT_CHOICE_ID)
  ) {
    return DEFAULT_VARIANT_CHOICE_ID
  }
  if (descriptor.id === 'variant' && selection && !hasExplicitOption)
    return undefined
  if (descriptor.type === 'boolean') {
    return descriptor.currentValue
  }
  if (descriptor.currentValue) {
    return descriptor.currentValue
  }
  return descriptor.options.find((option) => option.isDefault)?.id
}

export function getProviderOptionCurrentLabel(
  descriptor: ProviderOptionDescriptor | null | undefined,
  selection?: ModelSelection | null,
  reportedSelection?: ModelSelection | null,
): string | undefined {
  if (!descriptor) {
    return undefined
  }
  if (descriptor.type === 'boolean') {
    return typeof descriptor.currentValue === 'boolean'
      ? descriptor.currentValue
        ? 'On'
        : 'Off'
      : undefined
  }
  const currentValue = getProviderOptionCurrentValue(
    descriptor,
    selection,
    reportedSelection,
  )
  return (
    descriptor.options.find((option) => option.id === currentValue)?.label ??
    (getReportedOptionValue(descriptor.id, selection, reportedSelection) ===
    'default'
      ? 'Default'
      : descriptor.id === 'variant'
        ? 'Unknown'
        : undefined)
  )
}

export function buildProviderOptionSelectionsFromDescriptors(
  descriptors: ReadonlyArray<ProviderOptionDescriptor> | null | undefined,
): Array<ProviderOptionSelection> | undefined {
  if (!descriptors || descriptors.length === 0) {
    return undefined
  }

  const nextSelections: Array<ProviderOptionSelection> = []

  for (const descriptor of descriptors) {
    const value = getProviderOptionCurrentValue(descriptor)
    if (typeof value === 'string' || typeof value === 'boolean') {
      nextSelections.push({ id: descriptor.id, value })
    }
  }

  return nextSelections.length > 0 ? nextSelections : undefined
}

export function buildExplicitProviderOptionSelectionsFromDescriptors(
  descriptors: ReadonlyArray<ProviderOptionDescriptor> | null | undefined,
  selections: ReadonlyArray<ProviderOptionSelection> | null | undefined,
): Array<ProviderOptionSelection> | undefined {
  if (!selections || selections.length === 0) {
    return undefined
  }
  const explicitIds = new Set(
    withLegacyUltracodeEffort(descriptors, selections).map(({ id }) => id),
  )
  const normalized = buildProviderOptionSelectionsFromDescriptors(
    descriptors,
  )?.filter((selection) => explicitIds.has(selection.id))
  return normalized && normalized.length > 0 ? normalized : undefined
}

export function isClaudeUltrathinkPrompt(
  text: string | null | undefined,
): boolean {
  return typeof text === 'string' && /\bultrathink\b/i.test(text)
}

function trimOrNull<T extends string>(value: T | null | undefined): T | null {
  if (typeof value !== 'string') return null
  const trimmed = value.trim() as T
  return trimmed || null
}
