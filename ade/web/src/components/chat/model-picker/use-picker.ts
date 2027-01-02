/**
 * The picker without a look: what is open, searched, folded and picked.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { type ChangeEvent, useEffect, useRef, useState } from 'react'
import { useLiveAnnouncer } from '@/hooks/use-live-announcer'
import { DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import {
  isProviderInstancePickerReady,
  isProviderInstancePickerVisible,
  type ProviderInstanceEntry,
} from './lib/instances'
import { providerModelKey } from './lib/model-ordering'
import type { ModelPickerContentProps, PickerMemory } from './lib/picker-props'
import {
  adjacentModelPickerProvider,
  allPickerRowKeys,
  FAVORITES_TAB,
  filterPickerModels,
  flattenPickerModels,
  type ModelPickerItem,
  type PickerTab,
  pickerRows,
  providerIdOf,
  type SubProviderSection,
  shouldIncludeModelPickerOption,
  shouldOfferModelPickerSetup,
  sortByProvider,
  tallestTabUnits,
  withOlderAmongTheirs,
} from './lib/picker-rows'
import { placeOfStar, starsOffered } from './lib/star-place'
import { topModels } from './lib/top-models'
import type { ProviderInstanceId } from './lib/types'
import type { PickerLook } from './looks/look'
import type { ModelPickerListHandle } from './ModelPickerList'
import {
  modelPickerModelKey,
  modelPickerSubProviderSectionKey,
  parseModelPickerLegacySectionKey,
  parseModelPickerModelKey,
} from './modelPickerKeys'
import { pickerSearchKeys } from './pickerSearchKeys'
import {
  jumpLabel,
  MODEL_PICKER_JUMPS,
  usePickerShortcuts,
} from './usePickerShortcuts'

const NO_REASON = () => null
const NONE: ReadonlySet<ProviderInstanceId> = new Set()

/** One row, and all a look needs to draw it. */
export type PickerRow =
  | { kind: 'older'; key: string; isExpanded: boolean }
  | { kind: 'all'; key: string; isExpanded: boolean; count: number }
  | { kind: 'section'; section: SubProviderSection }
  | ({ kind: 'model' } & ModelRowProps)

/** The provider whose models start here. */
export interface ProviderHeading {
  id: string | null
  name: string
  /** The worker's own, for one this console doesn't know. */
  iconSvg?: string | undefined
  onConfigure: (() => void) | null
}

export interface ModelRowProps {
  model: ModelPickerItem
  /** Where a list by provider comes to the next one. */
  heading: ProviderHeading | null
  /** Off under a heading that already names the model's provider. */
  showSubProvider: boolean
  isFavorite: boolean
  isSelected: boolean
  /** The chat's own. */
  isActive: boolean
  jumpLabel: string | null
  disabledReason: string | null
  onToggleFavorite: (instanceId: ProviderInstanceId, slug: string) => void
  /** The level a starred one is used at, by its name. */
  startsAt: string | null
  /** Moves its star up or down; null where the order is not the person's. */
  onMove: ((step: 'up' | 'down' | 'first' | 'last') => void) | null
}

type Highlighted = { reason: string; index: number }

function toggled<T>(set: ReadonlySet<T>, value: T): ReadonlySet<T> {
  const next = new Set(set)
  if (!next.delete(value)) next.add(value)
  return next
}

/** Whether somebody last pressed a key, and not the screen or a mouse. */
function useLastInputWasKey() {
  const wasKey = useRef(false)
  useEffect(() => {
    const note = (event: Event) => {
      wasKey.current = event.type === 'keydown'
    }
    window.addEventListener('keydown', note, true)
    window.addEventListener('pointerdown', note, true)
    return () => {
      window.removeEventListener('keydown', note, true)
      window.removeEventListener('pointerdown', note, true)
    }
  }, [])
  return wasKey
}

/** The chat's own model, then what other chats ran on. */
const usedLastKeys = (props: ModelPickerContentProps) =>
  [
    { instanceId: props.activeInstanceId, model: props.model },
    ...(props.usedLast ?? []),
  ].map((one) => modelPickerModelKey(one.instanceId, one.model))

/**
 * What the picker knows and does, for whichever look draws it: the harness that
 * is looked at, the search, the rows and what each of them is, and every action.
 */
export function usePicker(
  props: ModelPickerContentProps,
  /** Which rows the look wants. */
  list: PickerLook['list'],
) {
  const {
    activeInstanceId,
    searchInputRef,
    modelOptionsByInstance,
    instanceEntries,
    getInstanceDisabledReason = NO_REASON,
    getModelDisabledReason = NO_REASON,
    onInstanceModelChange,
    onToggleModel,
    onRequestClose,
    onOpenProviderSetup,
  } = props
  const active = { instanceId: activeInstanceId, model: props.model }
  const { initialQuery = '' } = props
  const [searchQuery, setSearchQuery] = useState(
    () => props.memory?.current?.query ?? initialQuery,
  )
  const [searchHeight, setSearchHeight] = useState(0)
  const [rowsBefore, setRowsBefore] = useState(0)
  const modelListRef = useRef<ModelPickerListHandle | null>(null)
  const pickerContentRef = useRef<HTMLDivElement>(null)
  const highlightedRef = useRef<string | null>(null)
  const { announcement, announce } = useLiveAnnouncer()

  const favorites = new Set(
    props.favorites.map((favorite) =>
      providerModelKey(favorite.instanceId, favorite.model),
    ),
  )
  const optionsOf = (instanceId: ProviderInstanceId) =>
    modelOptionsByInstance.get(instanceId) ?? []
  const activeEntry = instanceEntries.find(
    (entry) => entry.instanceId === activeInstanceId,
  )
  const activeModel = optionsOf(activeInstanceId).find(
    (option) => option.slug === props.model,
  )
  const activeModelKey = props.model
    ? modelPickerModelKey(activeInstanceId, props.model)
    : null
  const selectedModelKeys = new Set(
    props.selectedModels?.map((selection) =>
      modelPickerModelKey(selection.instanceId, selection.model),
    ) ?? (activeModelKey ? [activeModelKey] : []),
  )

  const lockedInstanceIds = new Map(
    instanceEntries.flatMap((entry) => {
      const reason = getInstanceDisabledReason(entry)
      return reason ? [[entry.instanceId, reason] as const] : []
    }),
  )
  const isLocked = lockedInstanceIds.size > 0
  const canOpenProviderSetup = onOpenProviderSetup !== undefined
  const needsSetup = (entry: ProviderInstanceEntry) =>
    canOpenProviderSetup &&
    shouldOfferModelPickerSetup(entry, optionsOf(entry.instanceId))
  const showsMissingModel =
    activeEntry !== undefined &&
    !isProviderInstancePickerReady(activeEntry) &&
    optionsOf(activeInstanceId).some((option) =>
      shouldIncludeModelPickerOption(activeEntry, option, active),
    )
  const flatModels = flattenPickerModels(
    instanceEntries.filter((entry) => !lockedInstanceIds.has(entry.instanceId)),
    modelOptionsByInstance,
    active,
  )

  const [selectedTab, setSelectedTab] = useState<PickerTab>(() => {
    const before = props.memory?.current?.tab
    if (before) return before
    return list.starred === null ||
      isLocked ||
      showsMissingModel ||
      (activeEntry && needsSetup(activeEntry)) ||
      !flatModels.some((model) =>
        favorites.has(providerModelKey(model.instanceId, model.slug)),
      )
      ? activeInstanceId
      : FAVORITES_TAB
  })
  const remember = (next: Partial<PickerMemory>) => {
    if (props.memory)
      props.memory.current = { query: searchQuery, tab: selectedTab, ...next }
  }
  // A harness that left the catalogue meanwhile takes its tab along.
  const tab =
    (selectedTab === FAVORITES_TAB && list.starred !== null) ||
    instanceEntries.some((entry) => entry.instanceId === selectedTab)
      ? selectedTab
      : activeInstanceId
  const [expandedLegacyInstances, setExpandedLegacyInstances] = useState<
    ReadonlySet<ProviderInstanceId>
  >(
    () =>
      new Set(
        activeModel?.isLegacy &&
          !favorites.has(providerModelKey(activeInstanceId, props.model))
          ? [activeInstanceId]
          : [],
      ),
  )
  const [expandedInstances, setExpandedInstances] =
    useState<ReadonlySet<ProviderInstanceId>>(NONE)
  // As it was on opening: a pick must not move the rows under the pointer.
  const [usedLast, setUsedLast] = useState(() => usedLastKeys(props))
  // The chat's backend opens expanded, so its models show without a click.
  const [expandedSubProviderKeys, setExpandedSubProviderKeys] = useState<
    ReadonlySet<string>
  >(
    () =>
      new Set(
        activeModel?.subProvider
          ? [
              modelPickerSubProviderSectionKey(
                activeInstanceId,
                activeModel.subProvider,
              ),
            ]
          : [],
      ),
  )

  const byKey = useLastInputWasKey()
  const focusSearchInput = () =>
    searchInputRef.current?.focus({ preventScroll: true })
  const handleSelectInstance = (next: PickerTab) => {
    setSearchQuery('')
    setSelectedTab(next)
    remember({ query: '', tab: next })
    props.onTabChange?.(next)
    // Another list anyway: now the model just picked may come up in it.
    setUsedLast(usedLastKeys(props))
    highlightedRef.current = null
    // Focusing the search on touch raises the on-screen keyboard on every tap.
    // Somebody who came here by a key has a keyboard, and goes on in the list.
    if (!byKey.current && window.matchMedia?.('(pointer: coarse)').matches)
      return
    window.requestAnimationFrame(focusSearchInput)
  }

  const handleModelSelect = (
    slug: string,
    instanceId: ProviderInstanceId,
    additive = false,
  ): boolean => {
    if (getModelDisabledReason(instanceId, slug)) return false
    const option = optionsOf(instanceId).find((model) => model.slug === slug)
    if (!option || option.isUnavailable) return false
    if (additive && onToggleModel) onToggleModel(instanceId, slug)
    else onInstanceModelChange(instanceId, slug)
    return true
  }

  const subProvidersByInstance = new Map(
    instanceEntries.flatMap((entry) =>
      entry.snapshot.subProviders?.length
        ? [[entry.instanceId, entry.snapshot.subProviders] as const]
        : [],
    ),
  )
  const isSearching = searchQuery.trim().length > 0
  /** Still on the words it was opened with, before anyone typed. */
  const isAsked = isSearching && searchQuery === initialQuery
  const visibleEntries = instanceEntries.filter(isProviderInstancePickerVisible)
  const sidebarEntries = [
    ...visibleEntries.filter(
      (entry) => !lockedInstanceIds.has(entry.instanceId),
    ),
    ...visibleEntries.filter((entry) =>
      lockedInstanceIds.has(entry.instanceId),
    ),
  ]
  const reachableUnavailable = new Set(
    instanceEntries
      .filter(
        (entry) =>
          needsSetup(entry) ||
          (showsMissingModel && entry.instanceId === activeInstanceId),
      )
      .map((entry) => entry.instanceId),
  )

  const byProvider = list.byProvider === true && !isSearching
  const matching = filterPickerModels({
    models: flatModels,
    query: searchQuery,
    tab,
    favorites,
    instanceOrder: instanceEntries.map((entry) => entry.instanceId),
  })
  const filteredModels = byProvider ? sortByProvider(matching) : matching
  const isAllExpanded = tab !== FAVORITES_TAB && expandedInstances.has(tab)
  const top =
    tab === FAVORITES_TAB || isSearching
      ? null
      : topModels(
          filteredModels,
          favorites,
          usedLast,
          (model) =>
            getModelDisabledReason(model.instanceId, model.slug) === null,
          list,
        )
  const listed = pickerRows({
    models: filteredModels,
    top,
    isAllExpanded,
    tab,
    isSearching,
    favorites,
    subProviders:
      tab === FAVORITES_TAB ? undefined : subProvidersByInstance.get(tab),
    expandedLegacyInstances,
    expandedSubProviderKeys,
  })
  const rows = byProvider ? withOlderAmongTheirs(listed) : listed
  const modelByKey = new Map(
    rows.visibleModels.map((model) => [
      modelPickerModelKey(model.instanceId, model.slug),
      model,
    ]),
  )
  const jumpKeys = rows.visibleModels
    .filter(
      (model) =>
        !model.isUnavailable &&
        !getModelDisabledReason(model.instanceId, model.slug),
    )
    .slice(0, MODEL_PICKER_JUMPS)
    .map((model) => modelPickerModelKey(model.instanceId, model.slug))
  const setupEntries = isSearching
    ? []
    : instanceEntries.filter(
        (entry) =>
          !lockedInstanceIds.has(entry.instanceId) &&
          needsSetup(entry) &&
          (tab === FAVORITES_TAB
            ? // With models anywhere, "No favorites yet" says more than a sign-in.
              flatModels.length === 0
            : entry.instanceId === tab),
      )

  /** What Enter or a click on a row does. */
  const activate = (key: string, additive: boolean) => {
    const legacyInstanceId = parseModelPickerLegacySectionKey(key)
    if (legacyInstanceId) {
      setExpandedLegacyInstances((set) => toggled(set, legacyInstanceId))
      return
    }
    if (rows.all?.key === key && tab !== FAVORITES_TAB) {
      setExpandedInstances((set) => toggled(set, tab))
      // One picked further down comes up when the list gets short again.
      if (isAllExpanded) setUsedLast(usedLastKeys(props))
      return
    }
    if (rows.subProviders.has(key)) {
      setExpandedSubProviderKeys((set) => toggled(set, key))
      return
    }
    const model = parseModelPickerModelKey(key)
    if (model) handleModelSelect(model.slug, model.instanceId, additive)
  }

  usePickerShortcuts(pickerContentRef, {
    onJump: (index) => {
      const model = modelByKey.get(jumpKeys[index] ?? '')
      if (model && handleModelSelect(model.slug, model.instanceId))
        announce(`Model: ${model.name}`)
    },
    onAdjacentProvider: (direction) => {
      const next = adjacentModelPickerProvider({
        entries: sidebarEntries,
        selected: tab,
        direction,
        withFavorites: list.starred !== null,
        disabledInstanceIds: new Set(lockedInstanceIds.keys()),
        selectableUnavailableInstanceIds: reachableUnavailable,
      })
      handleSelectInstance(next)
      announce(
        next === FAVORITES_TAB
          ? (list.starred ?? '')
          : (instanceEntries.find((entry) => entry.instanceId === next)
              ?.displayName ?? next),
      )
    },
  })

  const onSearchKeyDown = pickerSearchKeys({
    query: searchQuery,
    highlighted: highlightedRef,
    firstMatch: isSearching ? (rows.keys[0] ?? null) : null,
    activeModelKey,
    onActivate: activate,
    onClose: onRequestClose,
    onPick: handleModelSelect,
    onFocusEffort: props.onFocusEffort,
    onFocusRail: (backwards) => {
      const sidebar = pickerContentRef.current?.querySelector(
        '[data-model-picker-sidebar]',
      )
      // Below the search it is no step back.
      if (
        backwards &&
        sidebar &&
        searchInputRef.current &&
        searchInputRef.current.compareDocumentPosition(sidebar) &
          Node.DOCUMENT_POSITION_FOLLOWING
      )
        return false
      const button =
        sidebar?.querySelector<HTMLButtonElement>(
          'button[aria-pressed="true"]:not(:disabled)',
        ) ?? sidebar?.querySelector<HTMLButtonElement>('button:not(:disabled)')
      button?.focus()
      return button != null
    },
  })

  const moverOf = (model: ModelPickerItem): ModelRowProps['onMove'] => {
    const { onMoveFavorite } = props
    if (!onMoveFavorite || isSearching || tab === FAVORITES_TAB) return null
    if (!favorites.has(providerModelKey(model.instanceId, model.slug)))
      return null
    const offered = new Set(optionsOf(model.instanceId).map(({ slug }) => slug))
    const stars = starsOffered(props.favorites, model.instanceId, offered)
    const at = stars.findIndex((star) => star.model === model.slug)
    if (at < 0 || stars.length < 2) return null
    return (step) => {
      const to = { up: at - 1, down: at + 1, first: 0, last: stars.length - 1 }[
        step
      ]
      if (to !== at && to >= 0 && to < stars.length)
        onMoveFavorite(
          model.instanceId,
          model.slug,
          placeOfStar(props.favorites, model.instanceId, offered, to),
        )
    }
  }

  const headingOf = (model: ModelPickerItem): ProviderHeading | null => {
    if (!byProvider || !model.provider) return null
    const { visibleModels } = rows
    const before = visibleModels[visibleModels.indexOf(model) - 1]
    if (before?.provider && providerIdOf(before) === providerIdOf(model))
      return null
    const id = providerIdOf(model)
    const { onConfigureProvider } = props
    return {
      id,
      name: model.provider,
      iconSvg: model.providerIcon,
      onConfigure:
        id && onConfigureProvider && model.instanceId === DEFAULT_HARNESS_ID
          ? () => onConfigureProvider(id)
          : null,
    }
  }

  /** What stands in a row, by its key. */
  const rowOf = (key: string): PickerRow | null => {
    if (rows.legacy?.key === key)
      return { kind: 'older', key, isExpanded: rows.legacy.isExpanded }
    if (rows.all?.key === key) return { kind: 'all', ...rows.all }
    const section = rows.subProviders.get(key)
    if (section) return { kind: 'section', section }
    const model = modelByKey.get(key)
    if (!model) return null
    const jump = jumpKeys.indexOf(key)
    return {
      kind: 'model',
      model,
      heading: headingOf(model),
      showSubProvider:
        model.subProvider === undefined ||
        top?.includes(model) === true ||
        !rows.subProviders.has(
          modelPickerSubProviderSectionKey(model.instanceId, model.subProvider),
        ),
      isFavorite: favorites.has(providerModelKey(model.instanceId, model.slug)),
      isSelected: selectedModelKeys.has(key),
      isActive: key === activeModelKey,
      jumpLabel: jump >= 0 ? jumpLabel(jump) : null,
      disabledReason: getModelDisabledReason(model.instanceId, model.slug),
      onToggleFavorite: props.onToggleFavorite,
      startsAt:
        props.favorites.find(
          (star) =>
            star.instanceId === model.instanceId && star.model === model.slug,
        )?.startsAt ?? null,
      onMove: moverOf(model),
    }
  }

  return {
    contentRef: pickerContentRef,
    announcement,
    tab,
    isSearching,
    found: filteredModels.length,
    /** The person asked for all of a long list; a search leaves it so. */
    isWholeList: isAllExpanded,
    /** How many models a long list starts with, also behind a search. */
    firstRows: isSearching ? rowsBefore : (top?.length ?? 0),
    /** The height of the longest tab's rows, in `--spacing` units. */
    rowUnits: tallestTabUnits(flatModels, favorites, subProvidersByInstance),
    searchHeight,
    combobox: {
      // `true` marks the first match of what is typed only. Base UI's own
      // `'always'`, missing from the type, also marks it on opening, unless
      // there is a value: it would mark that one, wherever it is.
      autoHighlight: (isAsked ? 'always' : true) as boolean,
      items: allPickerRowKeys(flatModels, subProvidersByInstance),
      filteredItems: rows.keys,
      inputValue: searchQuery,
      multiple: onToggleModel !== undefined,
      value: onToggleModel
        ? [...selectedModelKeys]
        : isAsked
          ? null
          : activeModelKey,
      onItemHighlighted: (key: unknown, details: Highlighted) => {
        highlightedRef.current = typeof key === 'string' ? key : null
        if (details.reason === 'keyboard' && details.index >= 0)
          modelListRef.current?.scrollIndexIntoView(details.index)
      },
      onValueChange: (value: unknown, details: { event: Event }) => {
        const key = Array.isArray(value)
          ? (value.find((item) => !selectedModelKeys.has(item)) ??
            [...selectedModelKeys].find((item) => !value.includes(item)))
          : value
        if (typeof key === 'string')
          activate(
            key,
            'shiftKey' in details.event && details.event.shiftKey === true,
          )
      },
    },
    search: {
      ref: searchInputRef,
      placeholder: 'Search models...',
      value: searchQuery,
      onChange: (event: ChangeEvent<HTMLInputElement>) => {
        if (!isSearching) {
          setSearchHeight(pickerContentRef.current?.offsetHeight ?? 0)
          setRowsBefore(top?.length ?? 0)
        } else if (!event.target.value.trim()) setUsedLast(usedLastKeys(props))
        setSearchQuery(event.target.value)
        remember({ query: event.target.value })
      },
      onKeyDown: onSearchKeyDown,
    },
    /** Null where there is no harness to look at. */
    harnesses:
      sidebarEntries.length > 0
        ? {
            /** None is open while a search goes over all of them. */
            selectedInstanceId: isSearching ? null : tab,
            chosenInstanceId: activeInstanceId,
            onSelectInstance: handleSelectInstance,
            onFocusSearch: focusSearchInput,
            instanceEntries: sidebarEntries,
            onAddProvider: props.onAddProvider,
            selectableUnavailableInstanceIds: reachableUnavailable,
            disabledInstanceIds: isLocked
              ? new Set(lockedInstanceIds.keys())
              : NONE,
            getDisabledInstanceTooltip: (entry: ProviderInstanceEntry) =>
              `${entry.displayName}: ${lockedInstanceIds.get(entry.instanceId) ?? ''}`,
          }
        : null,
    list: {
      listRef: modelListRef,
      itemKeys: rows.keys,
      chosenIndex: activeModelKey ? rows.keys.indexOf(activeModelKey) : -1,
      // A search opens on its first match.
      startsAtChosen: !isSearching,
    },
    rowOf,
    reasonForAll: props.reasonForAll ?? null,
    notices: {
      setupEntries,
      onOpenProviderSetup,
      isLoading:
        tab !== FAVORITES_TAB && props.loadingInstanceIds?.has(tab) === true,
    },
    /** Why nothing can be changed, what a pick would do: in every look. */
    foot: props.listFooter,
  }
}

export type Picker = ReturnType<typeof usePicker>
