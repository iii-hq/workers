/**
 * What is chosen for a model, and how a change is written back: every option
 * of its list, whatever it is called.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import {
  buildProviderOptionSelectionsFromDescriptors,
  getProviderOptionCurrentLabel,
  getProviderOptionDescriptors,
} from './lib/model-options'
import {
  getDescriptorStringValue,
  getTraitSelectChange,
  replaceDescriptorCurrentValue,
} from './lib/model-traits'
import type {
  ModelSelection,
  ProviderInstanceId,
  ProviderOptionDescriptor,
  ProviderOptionSelection,
} from './lib/types'
import type { ModelEsque } from './providerIconUtils'

type ProviderOptions = ReadonlyArray<ProviderOptionSelection>

/**
 * All the picker reads from the prompt while rendering. Passing this instead of
 * the prompt keeps the picker from re-rendering on every keystroke.
 */
export type PromptUltrathink = 'none' | 'prefix' | 'body'

const SAVED_OPTION_LABELS: Readonly<Record<string, string>> = {
  agent: 'Agent',
  effort: 'Effort',
  reasoningEffort: 'Reasoning effort',
  variant: 'Reasoning',
}

function savedOptionLabel(id: string): string {
  const saved = SAVED_OPTION_LABELS[id]
  return saved !== undefined
    ? saved
    : id
        .replace(/([a-z0-9])([A-Z])/g, '$1 $2')
        .replace(/^./, (character) => character.toUpperCase())
}

function buildUnavailableModelOptionDescriptors(
  selections: ProviderOptions | null | undefined,
): ReadonlyArray<ProviderOptionDescriptor> {
  return (selections ?? []).map((selection) =>
    typeof selection.value === 'boolean'
      ? {
          id: selection.id,
          label: savedOptionLabel(selection.id),
          type: 'boolean' as const,
          currentValue: selection.value,
        }
      : {
          id: selection.id,
          label: savedOptionLabel(selection.id),
          type: 'select' as const,
          options: [{ id: selection.value, label: selection.value }],
          currentValue: selection.value,
        },
  )
}

function getSelectedTraits(
  models: ReadonlyArray<ModelEsque>,
  model: string | null | undefined,
  promptUltrathink: PromptUltrathink,
  modelOptions: ProviderOptions | null | undefined,
  allowPromptInjectedEffort: boolean,
) {
  const row = models.find((candidate) => candidate.slug === model)
  const caps = row?.capabilities ?? {}
  // What was chosen for a model that is away stays to be read.
  const modelIsUnavailable =
    Boolean(model) && (!row || row.isUnavailable === true)
  const descriptors = modelIsUnavailable
    ? buildUnavailableModelOptionDescriptors(modelOptions)
    : getProviderOptionDescriptors({
        caps,
        selections: modelOptions,
      })
  const selectDescriptors = descriptors.filter(
    (
      descriptor,
    ): descriptor is Extract<ProviderOptionDescriptor, { type: 'select' }> =>
      descriptor.type === 'select',
  )
  const booleanDescriptors = descriptors.filter(
    (
      descriptor,
    ): descriptor is Extract<ProviderOptionDescriptor, { type: 'boolean' }> =>
      descriptor.type === 'boolean',
  )
  const primarySelectDescriptor = selectDescriptors[0] ?? null
  const contextWindowDescriptor =
    selectDescriptors.find((descriptor) => descriptor.id === 'contextWindow') ??
    null
  const agentDescriptor =
    selectDescriptors.find((descriptor) => descriptor.id === 'agent') ?? null
  const fastModeDescriptor =
    booleanDescriptors.find((descriptor) => descriptor.id === 'fastMode') ??
    null
  const thinkingDescriptor =
    booleanDescriptors.find((descriptor) => descriptor.id === 'thinking') ??
    null

  const ultrathinkPromptControlled =
    allowPromptInjectedEffort &&
    (primarySelectDescriptor?.promptInjectedValues?.length ?? 0) > 0 &&
    promptUltrathink !== 'none'
  const ultrathinkInBodyText =
    ultrathinkPromptControlled && promptUltrathink === 'body'
  const effort =
    (ultrathinkPromptControlled
      ? 'ultrathink'
      : getDescriptorStringValue(primarySelectDescriptor)) ?? null
  const thinkingEnabled =
    typeof thinkingDescriptor?.currentValue === 'boolean'
      ? thinkingDescriptor.currentValue
      : null
  const contextWindow = getDescriptorStringValue(contextWindowDescriptor)
  const selectedAgent = getDescriptorStringValue(agentDescriptor)
  const selectedAgentLabel = agentDescriptor
    ? getProviderOptionCurrentLabel(agentDescriptor)
    : null

  return {
    caps,
    descriptors,
    selectDescriptors,
    booleanDescriptors,
    primarySelectDescriptor,
    contextWindowDescriptor,
    agentDescriptor,
    fastModeDescriptor,
    thinkingDescriptor,
    effort,
    thinkingEnabled,
    contextWindow,
    ultrathinkPromptControlled,
    ultrathinkInBodyText,
    selectedAgent,
    selectedAgentLabel,
    modelIsUnavailable,
  }
}

export function getTraitsSectionVisibility(input: {
  models: ReadonlyArray<ModelEsque>
  model: string | null | undefined
  promptUltrathink?: PromptUltrathink | undefined
  modelOptions?: ProviderOptions | null | undefined
  allowPromptInjectedEffort?: boolean
}) {
  const selected = getSelectedTraits(
    input.models,
    input.model,
    input.promptUltrathink ?? 'none',
    input.modelOptions,
    input.allowPromptInjectedEffort ?? true,
  )

  const showEffort = selected.primarySelectDescriptor !== null
  const showThinking = selected.thinkingDescriptor !== null
  const showFastMode = selected.fastModeDescriptor !== null
  const showContextWindow = selected.contextWindowDescriptor !== null
  const showAgent = selected.agentDescriptor !== null

  return {
    ...selected,
    showEffort,
    showThinking,
    showFastMode,
    showContextWindow,
    showAgent,
    hasAnyControls:
      showEffort ||
      showThinking ||
      showFastMode ||
      showContextWindow ||
      showAgent ||
      (selected.modelIsUnavailable && selected.descriptors.length > 0),
  }
}

export interface TraitsMenuContentProps {
  instanceId?: ProviderInstanceId
  models: ReadonlyArray<ModelEsque>
  model: string | null | undefined
  promptUltrathink?: PromptUltrathink | undefined
  /** Receives an edit of the live prompt; the picker never holds the prompt text itself. */
  onPromptEdit?: (edit: (prompt: string) => string) => void
  modelOptions?: ProviderOptions | null | undefined
  reportedModelSelection?: ModelSelection | null | undefined
  allowPromptInjectedEffort?: boolean
  /** Gets all options as they are after a click, and which one was clicked. */
  onModelOptionsChange: (
    nextOptions: ProviderOptions | undefined,
    changedId: string,
  ) => void
}

export type TraitsSelectionInput = TraitsMenuContentProps

/** The model's traits with their shown values, and writers that persist a change. */
export function traitsSelection({
  instanceId,
  models,
  model,
  promptUltrathink,
  onPromptEdit,
  modelOptions,
  reportedModelSelection,
  allowPromptInjectedEffort = true,
  onModelOptionsChange: updateModelOptions,
}: TraitsSelectionInput) {
  const modelSelection =
    instanceId && model
      ? { instanceId, model, options: modelOptions ?? [] }
      : null
  const selected = getTraitsSectionVisibility({
    models,
    model,
    promptUltrathink,
    modelOptions,
    allowPromptInjectedEffort,
  })
  return {
    ...selected,
    /** The option a select shows, where an Ultrathink prompt owns the primary select. */
    selectValue: (
      descriptor: Extract<ProviderOptionDescriptor, { type: 'select' }>,
    ) =>
      selected.ultrathinkPromptControlled &&
      descriptor.id === selected.primarySelectDescriptor?.id
        ? 'ultrathink'
        : (getDescriptorStringValue(
            descriptor,
            modelSelection,
            reportedModelSelection,
          ) ?? ''),
    currentLabel: (descriptor: ProviderOptionDescriptor) =>
      getProviderOptionCurrentLabel(
        descriptor,
        modelSelection,
        reportedModelSelection,
      ),
    changeSelect: (
      descriptor: Extract<ProviderOptionDescriptor, { type: 'select' }>,
      value: string,
    ) => {
      // Whether a pick applies, and the options it writes, do not depend on the prompt text.
      const change = getTraitSelectChange(selected, descriptor, '', value)
      if (!change) return
      onPromptEdit?.(
        (prompt) =>
          getTraitSelectChange(selected, descriptor, prompt, value)?.prompt ??
          prompt,
      )
      updateModelOptions(change.modelOptions, descriptor.id)
    },
    changeBoolean: (descriptorId: string, value: boolean) => {
      updateModelOptions(
        buildProviderOptionSelectionsFromDescriptors(
          replaceDescriptorCurrentValue(
            selected.descriptors,
            descriptorId,
            value,
          ),
        ),
        descriptorId,
      )
    },
  }
}

export type TraitsSelection = ReturnType<typeof traitsSelection>

export const ULTRATHINK_IN_BODY_NOTE =
  'Your prompt contains "ultrathink" in the text. Remove it to change this option.'
