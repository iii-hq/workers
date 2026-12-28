/**
 * What is chosen for a model, and how a change is written back: every option
 * of its list, whatever it is called.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import type { DraftPrompt } from '@/lib/prompt-words'
import { choiceLabel } from './lib/iii-models'
import {
  buildProviderOptionSelectionsFromDescriptors,
  getProviderOptionCurrentLabel,
  getProviderOptionDescriptors,
} from './lib/model-options'
import {
  getDescriptorStringValue,
  primarySelect,
  replaceDescriptorCurrentValue,
} from './lib/model-traits'
import type {
  ModelSelection,
  ProviderInstanceId,
  ProviderOptionChoice,
  ProviderOptionDescriptor,
  ProviderOptionSelection,
} from './lib/types'
import type { ModelEsque } from './providerIconUtils'

type ProviderOptions = ReadonlyArray<ProviderOptionSelection>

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

/** The levels that are a word in the prompt. */
function promptLevelsOf(
  descriptor: Extract<ProviderOptionDescriptor, { type: 'select' }> | null,
): ProviderOptionChoice[] {
  return (descriptor?.promptInjectedValues ?? []).map(
    (word) =>
      descriptor?.options.find(({ id }) => id === word) ?? {
        id: word,
        label: choiceLabel(word),
      },
  )
}

function getSelectedTraits(
  models: ReadonlyArray<ModelEsque>,
  model: string | null | undefined,
  prompt: DraftPrompt | undefined,
  modelOptions: ProviderOptions | null | undefined,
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
  const primarySelectDescriptor = primarySelect(selectDescriptors)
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

  const wordLevels = prompt ? promptLevelsOf(primarySelectDescriptor) : []
  const promptLevel = wordLevels.find(({ id }) => id === prompt?.word) ?? null
  // In front of a `/command` there is no place for a word.
  const promptLevels = wordLevels.filter(
    (level) => level === promptLevel || !prompt?.isCommand,
  )
  const promptInBodyText = promptLevel !== null && prompt?.at === 'body'
  const effort =
    promptLevel?.id ?? getDescriptorStringValue(primarySelectDescriptor)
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
    promptLevels,
    promptLevel,
    promptInBodyText,
    selectedAgent,
    selectedAgentLabel,
    modelIsUnavailable,
  }
}

export function getTraitsSectionVisibility(input: {
  models: ReadonlyArray<ModelEsque>
  model: string | null | undefined
  prompt?: DraftPrompt | undefined
  modelOptions?: ProviderOptions | null | undefined
}) {
  const selected = getSelectedTraits(
    input.models,
    input.model,
    input.prompt,
    input.modelOptions,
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
    // Whatever the model lists has a place in the picker.
    hasAnyControls: selected.descriptors.length > 0,
  }
}

export interface TraitsMenuContentProps {
  instanceId?: ProviderInstanceId
  models: ReadonlyArray<ModelEsque>
  model: string | null | undefined
  /** The draft the options are for; absent where there is none. */
  prompt?: DraftPrompt | undefined
  modelOptions?: ProviderOptions | null | undefined
  reportedModelSelection?: ModelSelection | null | undefined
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
  prompt,
  modelOptions,
  reportedModelSelection,
  onModelOptionsChange: updateModelOptions,
}: TraitsSelectionInput) {
  const modelSelection =
    instanceId && model
      ? { instanceId, model, options: modelOptions ?? [] }
      : null
  const selected = getTraitsSectionVisibility({
    models,
    model,
    prompt,
    modelOptions,
  })
  return {
    ...selected,
    /** The option a select shows, where a word in the prompt owns the primary select. */
    selectValue: (
      descriptor: Extract<ProviderOptionDescriptor, { type: 'select' }>,
    ) =>
      selected.promptLevel &&
      descriptor.id === selected.primarySelectDescriptor?.id
        ? selected.promptLevel.id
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
      const isPrimary = descriptor.id === selected.primarySelectDescriptor?.id
      if (!value || (isPrimary && selected.promptInBodyText)) return
      if (descriptor.promptInjectedValues?.includes(value)) {
        if (isPrimary && value !== selected.promptLevel?.id)
          if (!prompt?.isCommand) prompt?.setPrefix(value)
        return
      }
      if (isPrimary && selected.promptLevel) prompt?.setPrefix(null)
      updateModelOptions(
        buildProviderOptionSelectionsFromDescriptors(
          replaceDescriptorCurrentValue(
            selected.descriptors,
            descriptor.id,
            value,
          ),
        ),
        descriptor.id,
      )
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

export const promptInBodyNote = (word: string) =>
  `Your prompt contains "${word}" in the text. Remove it to change this option.`
