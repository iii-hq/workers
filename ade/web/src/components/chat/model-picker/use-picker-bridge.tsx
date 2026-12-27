/**
 * iii's side of the picker: its harnesses and models in, a pick and the chosen
 * options out. The picker itself is T3 Code's and knows none of this.
 */
import { useRef } from 'react'
import { useHarnessModels } from '@/hooks/use-harness-models'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import {
  BUILT_IN_HARNESS,
  DEFAULT_HARNESS_ID,
  type HarnessEntry,
  harnessPickable,
} from '@/lib/harnesses'
import { useHiddenModels } from '@/lib/hidden-models'
import { isTakenOver } from '@/lib/level-notes'
import { requestModelLibrary } from '@/lib/model-library/open'
import type { ProviderListEntry } from '@/lib/models-catalog'
import {
  listedIn,
  rememberEffort,
  savePinnedModels,
  toggleStar,
  usePinnedModels,
} from '@/lib/pinned-models'
import { toggleModel } from '@/lib/several-models'
import { playUiSound } from '@/lib/ui-sounds'
import { GENERAL_ANCHOR } from '@/pages/Configuration/lib/general-settings-index'
import { openGeneralSettingsRow } from '@/pages/Configuration/lib/reveal-general-row'
import {
  CATALOG_MODEL_KEY_SEP,
  DEFAULT_SPEED,
  type ModelId,
  type ModelOption,
  type SpeedLevel,
  type ThinkingLevel,
} from '@/types/chat'
import type { SeveralModels } from '../composer/host'
import { HarnessMark } from '../HarnessMark'
import { ModelMark } from '../ModelMark'
import { modelNameFromId, providerForModel } from '../model-picker-presentation'
import { ComposerEffortColumn } from './ComposerEffortColumn'
import { ComposerPickerFooter } from './ComposerPickerFooter'
import type { DockedModelPickerProps } from './DockedModelPicker'
import { describeComposerEffort } from './describeComposerEffort'
import {
  chosenOptions,
  effortOn,
  isEffort,
  isSpeedField,
  optionDescriptorsOf,
  pickerModels,
  speedOf,
  withOptions,
} from './lib/iii-models'
import {
  AUTOMATIC_MODEL,
  OWN_MODEL,
  ownModelRow,
  providerLabel,
  providerReason,
} from './lib/iii-reasons'
import { providerInstanceEntry } from './lib/instances'
import type { ModelPick } from './lib/picker-props'
import type { ProviderOptionSelection } from './lib/types'
import { PickerNote } from './PickerNote'
import { SeveralModelsColumn } from './SeveralModelsColumn'
import type { ChosenModel, HarnessChoice, ModelPickerAutomatic } from './types'

export interface PickerBridgeInput {
  value: ModelId | null
  options: ModelOption[]
  /** The harness `options` belong to: the chat's. */
  harness?: string
  /** Every harness, when the picker chooses one too. */
  choice?: HarnessChoice
  /** Providers declared to the router; defaults to the chat context's. */
  providers?: ProviderListEntry[]
  thinkingLevel: ThinkingLevel
  /** A host that asks first answers with a promise of whether it took it. */
  onChange: (next: ModelId, thinkingLevel?: ThinkingLevel) => unknown
  onThinkingLevelChange: (next: ThinkingLevel) => void
  speed?: SpeedLevel
  /** Absent hides the speed. */
  onSpeedChange?: (next: SpeedLevel) => void
  /** What was chosen beside effort and speed. */
  modelOptions?: ReadonlyArray<ProviderOptionSelection>
  /** Absent hides those options. */
  onModelOptionsChange?: (next: ProviderOptionSelection[]) => void
  /** Why the agent did not take an option that was clicked. */
  optionsError?: string | null
  /** False for a field that stores only a model: no options at all. */
  showReasoningEffort?: boolean
  /** False for a harness that takes no effort: its other options still show. */
  takesEffort?: boolean
  automatic?: ModelPickerAutomatic
  /** Why nothing can be changed here; the models can still be looked at. */
  lockedReason?: string | null
  /** A picked model is being checked: nothing else is taken meanwhile. */
  switching?: boolean
  /** Adding a provider and setting one up belong to this picker. */
  showProviderConfiguration?: boolean
  /** Where a provider is added, when not in the Providers dialog. */
  onAddProvider?: () => void
  loading?: boolean
  /** Asking several models at once, where the host can. */
  several?: SeveralModels
}

const DEFAULT_EFFORT: ThinkingLevel = 'default'
const CHECKING = 'Checking whether this chat fits the model…'

/** The chat's harness; without a catalogue iii, or a bare entry for an agent. */
function ownEntry(
  harness: string,
  choice: HarnessChoice | undefined,
): HarnessEntry {
  return (
    choice?.entries.find(({ id }) => id === harness) ??
    (harness === DEFAULT_HARNESS_ID
      ? BUILT_IN_HARNESS
      : { ...BUILT_IN_HARNESS, id: harness, name: harness, worker: harness })
  )
}

export function usePickerBridge(
  input: PickerBridgeInput,
  { open, onClose }: { open: boolean; onClose: () => void },
): {
  picker: Omit<DockedModelPickerProps, 'modelLabel' | 'searchInputRef'>
  /** The model's, or the agent's for a model of its own. */
  logo: React.ReactNode
  suffix: React.ReactNode
  detail: string | null
  /** The models that are asked together; absent for one. */
  several?: ReadonlyArray<ChosenModel>
} {
  const {
    value,
    options,
    harness = DEFAULT_HARNESS_ID,
    choice,
    thinkingLevel,
    speed = DEFAULT_SPEED,
    showReasoningEffort = true,
    takesEffort = true,
    automatic,
    lockedReason = null,
    switching = false,
    showProviderConfiguration = true,
    loading = false,
    several,
  } = input
  const ctx = useConversationsCtxOptional()
  const stored = usePinnedModels()
  const hidden = useHiddenModels()
  const ownProviders = input.providers ?? ctx?.presentProviders ?? []
  const own = ownEntry(harness, choice)
  const entries = choice?.entries.some(({ id }) => id === harness)
    ? choice.entries
    : [own, ...(choice?.entries ?? [])]
  const readable = (entry: HarnessEntry) =>
    harnessPickable(entry) && entry.capabilities.model
  const modelsOf = useHarnessModels(
    open
      ? entries
          .filter((entry) => entry.id !== harness && readable(entry))
          .map(({ id }) => id)
      : [],
  )
  // Right after a pick in another harness the chat has not read its list yet;
  // the picker has, and goes on with it.
  const known = modelsOf(harness)
  const fresh = options.length === 0 && known.options.length > 0
  const reading = loading && !fresh
  const listOf = (entry: HarnessEntry) =>
    entry.id !== harness
      ? modelsOf(entry.id)
      : {
          options: fresh ? known.options : options,
          providers: fresh ? known.providers : ownProviders,
          state: reading ? ('loading' as const) : ('ready' as const),
        }

  const model = !own.capabilities.model
    ? OWN_MODEL
    : (value ?? (automatic ? AUTOMATIC_MODEL : ''))
  const instanceEntries = entries.map((entry) => {
    const list = listOf(entry)
    const isOwn = entry.id === harness
    const offered = list.options.filter(
      ({ id }) => !hidden[entry.id]?.includes(id) || (isOwn && id === value),
    )
    const models = !entry.capabilities.model
      ? [ownModelRow(entry)]
      : pickerModels(offered, {
          providerName: (id) => providerLabel(list.providers, id),
          ...(isOwn ? { current: value, loading: reading } : {}),
        })
    return providerInstanceEntry(
      entry,
      {
        state: entry.capabilities.model ? list.state : 'ready',
        models:
          isOwn && automatic
            ? [
                { slug: AUTOMATIC_MODEL, name: automatic.label, isFixed: true },
                ...models,
              ]
            : models,
        ...(entry.id === DEFAULT_HARNESS_ID &&
        list.state === 'ready' &&
        list.options.length === 0
          ? list.providers.length > 0
            ? {
                notice: 'No models yet. Check your providers.',
                setupLabel: 'Open providers',
              }
            : {
                notice: 'No models yet. Add a provider to get some.',
                setupLabel: 'Add a provider',
              }
          : list.options.length > 0 && offered.length === 0
            ? {
                notice: `You hid all models of ${entry.name}.`,
                setupLabel: 'Open settings',
              }
            : {}),
      },
      DEFAULT_HARNESS_ID,
    )
  })
  const modelOptionsByInstance = new Map(
    instanceEntries.map((entry) => [entry.instanceId, entry.models]),
  )

  // The effort each model was last at here, for the way back.
  const remembered = useRef(new Map<string, ThinkingLevel>())
  const remember = (instanceId: string, id: ModelId, level: ThinkingLevel) => {
    if (isTakenOver(level)) remembered.current.set(`${instanceId}/${id}`, level)
  }
  const optionOf = (instanceId: string, id: ModelId) => {
    const entry = entries.find((one) => one.id === instanceId)
    return entry && listOf(entry).options.find((option) => option.id === id)
  }
  /** What can be changed here for a model. */
  const descriptorsOf = (
    option: ModelOption | undefined,
    withEffort = takesEffort,
  ) => {
    if (!option) return []
    const inSpeedField = isSpeedField(option)
    return optionDescriptorsOf(option).filter((descriptor) =>
      isEffort(descriptor)
        ? withEffort
        : inSpeedField(descriptor)
          ? input.onSpeedChange !== undefined
          : // An agent's own mode has its pill beside the picker.
            input.onModelOptionsChange !== undefined &&
            descriptor.role !== 'mode',
    )
  }
  const chosenModel = optionOf(harness, model)
  const descriptors = descriptorsOf(chosenModel)
  const fixed = lockedReason !== null || switching || reading
  const traits = {
    instanceId: harness,
    model,
    models: (modelOptionsByInstance.get(harness) ?? []).map((one) =>
      one.slug === model
        ? { ...one, capabilities: { optionDescriptors: descriptors } }
        : one,
    ),
    // A model that is away stays to be read, with what was chosen for it.
    modelOptions: chosenModel
      ? chosenOptions(chosenModel, {
          thinkingLevel,
          speed,
          modelOptions: input.modelOptions,
        })
      : [
          ...(thinkingLevel === DEFAULT_EFFORT
            ? []
            : [{ id: 'effort', value: thinkingLevel }]),
          ...(input.modelOptions ?? []),
        ],
    onModelOptionsChange: (
      next: ReadonlyArray<ProviderOptionSelection> | undefined,
      changedId: string,
    ) => {
      const change = next?.find(({ id }) => id === changedId)
      const descriptor = descriptors.find(({ id }) => id === changedId)
      if (fixed || !chosenModel || !change || !descriptor) return
      playUiSound('tick')
      if (isEffort(descriptor)) {
        const effort = String(change.value)
        remember(harness, model, effort)
        savePinnedModels(rememberEffort(stored, model, harness, effort))
        input.onThinkingLevelChange(effort)
      } else if (isSpeedField(chosenModel)(descriptor)) {
        input.onSpeedChange?.(speedOf(change))
      } else {
        input.onModelOptionsChange?.(
          withOptions(input.modelOptions ?? [], [change]),
        )
      }
    },
  }
  const { suffix, detail } =
    showReasoningEffort && value
      ? describeComposerEffort(traits, 'label', 'sm')
      : { suffix: null, detail: null }

  /** The effort a model starts at: where it was here, else its favorite's. */
  const startOf = (instanceId: string, id: ModelId): ThinkingLevel =>
    effortOn(
      descriptorsOf(
        optionOf(instanceId, id),
        instanceId === harness
          ? takesEffort
          : entries.find((entry) => entry.id === instanceId)?.capabilities
              .effort,
      ),
      remembered.current.get(`${instanceId}/${id}`) ??
        listedIn(stored, instanceId).find((one) => one.id === id && !one.off)
          ?.effort ??
        DEFAULT_EFFORT,
    )

  const pick = (instanceId: string, slug: string) => {
    playUiSound('switch')
    if (slug === AUTOMATIC_MODEL) {
      automatic?.onSelect()
      onClose()
      return
    }
    if (value) remember(harness, value, thinkingLevel)
    if (instanceId !== harness) {
      const entry = entries.find(({ id }) => id === instanceId)
      if (!entry || !choice) return
      const start = startOf(instanceId, slug)
      remember(instanceId, slug, start)
      const id = slug === OWN_MODEL ? null : slug
      const { asks } = choice.onPick(entry, id, start)
      if (asks || id === null) onClose()
      return
    }
    // Its own model again: the chat's effort stands.
    if (slug === OWN_MODEL || slug === value) return
    const start = startOf(harness, slug)
    const result = input.onChange(slug, start)
    const apply = () => {
      if (start !== thinkingLevel) input.onThinkingLevelChange(start)
    }
    // A model switch in a started chat: the effort only once it is made. The
    // host asks or says why not, behind the picker.
    if (result instanceof Promise)
      void result.then(
        (accepted) => (accepted === true ? apply() : onClose()),
        onClose,
      )
    else apply()
  }

  // Without a model of its own in the chat there is nothing to add one to.
  const canAskSeveral =
    several !== undefined && value !== null && own.capabilities.model
  const toggle = (instanceId: string, slug: string) => {
    if (!several || !value) return
    // An agent that runs what it is set to has no model to name.
    if (slug === OWN_MODEL || slug === AUTOMATIC_MODEL) {
      several.onChange(null)
      pick(instanceId, slug)
      return
    }
    playUiSound('switch')
    const next = toggleModel(
      several.choices ?? [
        {
          harness,
          model: value,
          thinkingLevel,
          speed,
          ...(input.modelOptions?.length
            ? { modelOptions: [...input.modelOptions] }
            : {}),
        },
      ],
      {
        harness: instanceId,
        model: slug,
        thinkingLevel: startOf(instanceId, slug),
      },
    )
    several.onChange(next.length > 1 ? next : null)
    // One is left, and it is the chat's from here on.
    const [last] = next
    if (next.length === 1 && (last.harness !== harness || last.model !== value))
      pick(last.harness, last.model)
  }
  const selected = canAskSeveral ? several.choices : null
  const chosen = selected?.map((choice) => {
    const entry = entries.find(({ id }) => id === choice.harness)
    const model = modelOptionsByInstance
      .get(choice.harness)
      ?.find((one) => one.slug === choice.model)
    const effort = descriptorsOf(
      optionOf(choice.harness, choice.model),
      true,
    ).find(isEffort)
    return {
      harness: choice.harness,
      model: choice.model,
      entry: entry ?? ownEntry(choice.harness, undefined),
      name: model?.name ?? modelNameFromId(choice.model),
      // "Default (Medium)" would leave no room for the name.
      level:
        effort?.type === 'select'
          ? effort.options
              .find(({ id }) => id === choice.thinkingLevel)
              ?.label.replace(/^Default \((.+)\)$/, '$1')
          : undefined,
    }
  })

  const addProvider =
    input.onAddProvider ?? (() => requestModelLibrary({ view: 'add-provider' }))
  const canConfigure = showProviderConfiguration && ctx !== null
  // Said only where a pick can do it: most chats can't move to every harness.
  const canMove = entries.some(
    (entry) =>
      entry.id !== harness &&
      harnessPickable(entry) &&
      !choice?.reasonFor(entry),
  )
  const note = switching
    ? CHECKING
    : lockedReason
      ? null
      : canMove
        ? (choice?.note ?? null)
        : null

  // Without a provider in its id, or with the agent for one, it's the agent's own.
  const provider = value?.includes(CATALOG_MODEL_KEY_SEP)
    ? providerForModel(value)
    : null
  const logo =
    !value || !own.capabilities.model ? null : provider &&
      provider !== harness ? (
      <ModelMark
        modelId={value}
        modelLabel={options.find(({ id }) => id === value)?.label}
        providerId={provider}
        providerIconSvg={
          ownProviders.find(({ id }) => id === provider)?.icon_svg
        }
        providerLabel={providerLabel(ownProviders, provider) ?? value}
        className="mx-0! size-4"
      />
    ) : (
      <HarnessMark harness={own} className="mx-0! size-4" />
    )

  return {
    logo,
    suffix: chosen ? null : suffix,
    detail: chosen ? null : detail,
    several: chosen,
    picker: {
      activeInstanceId: harness,
      model,
      instanceEntries,
      modelOptionsByInstance,
      loadingInstanceIds: new Set(
        entries
          .filter((entry) => readable(entry) || entry.id === harness)
          .filter((entry) => listOf(entry).state === 'loading')
          .map(({ id }) => id),
      ),
      favorites: entries.flatMap(({ id }): ModelPick[] =>
        listedIn(stored, id)
          .filter((entry) => !entry.off)
          .map((entry) => ({ instanceId: id, model: entry.id })),
      ),
      onToggleFavorite: (instanceId, slug) =>
        savePinnedModels(
          toggleStar(
            stored,
            slug,
            instanceId,
            instanceId === harness && slug === value
              ? thinkingLevel
              : startOf(instanceId, slug),
          ),
        ),
      // One that needs signing in says so itself, and can be opened for that.
      getInstanceDisabledReason: ({ instanceId, harness: entry }) =>
        instanceId === harness || !harnessPickable(entry)
          ? null
          : (choice?.reasonFor(entry) ?? null),
      getModelDisabledReason: (instanceId, slug) => {
        if (lockedReason) return lockedReason
        if (switching) return CHECKING
        const entry = entries.find(({ id }) => id === instanceId)
        return entry && slug !== AUTOMATIC_MODEL && slug !== OWN_MODEL
          ? providerReason(listOf(entry).providers, slug)
          : null
      },
      onInstanceModelChange: (instanceId, slug) => {
        several?.onChange(null)
        pick(instanceId, slug)
      },
      ...(canAskSeveral
        ? {
            onToggleModel: toggle,
            selectedModels: chosen?.map((one) => ({
              instanceId: one.harness,
              model: one.model,
            })),
          }
        : {}),
      ...(choice || canConfigure
        ? {
            onOpenProviderSetup: (instanceId: string) => {
              // A page of the phone's sheet opens in it; the rest over all.
              if (instanceId !== DEFAULT_HARNESS_ID) {
                onClose()
                openGeneralSettingsRow([GENERAL_ANCHOR.harnesses])
              } else if (input.onAddProvider) input.onAddProvider()
              else {
                onClose()
                const { options: models, providers } = listOf(
                  ownEntry(instanceId, choice),
                )
                // One that is there but not set up is found among the others.
                requestModelLibrary(
                  models.length > 0 || providers.length > 0
                    ? { view: 'library' }
                    : { view: 'add-provider' },
                )
              }
            },
          }
        : {}),
      ...(canConfigure ||
      choice?.entries.some(({ id }) => id === DEFAULT_HARNESS_ID)
        ? { onAddProvider: addProvider }
        : {}),
      listFooter: (
        <>
          {/* Always there, so that a reader hears what comes into it. */}
          <span role="status" className="sr-only">
            {switching ? CHECKING : ''}
          </span>
          {lockedReason || note || input.optionsError ? (
            <PickerNote locked={lockedReason} error={input.optionsError}>
              {note}
            </PickerNote>
          ) : null}
        </>
      ),
      optionsDisabled: fixed,
      ...(chosen
        ? { effortColumn: <SeveralModelsColumn models={chosen} /> }
        : showReasoningEffort
          ? {
              effortColumn: <ComposerEffortColumn traits={traits} />,
              footer: <ComposerPickerFooter traits={traits} />,
            }
          : {}),
    },
  }
}
