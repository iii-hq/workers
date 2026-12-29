/**
 * The picker without its popup: the harness rail, the search and the rows.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { type CSSProperties, useRef, useState } from 'react'
import { LiveRegion } from '@/components/ui/LiveRegion'
import { useLiveAnnouncer } from '@/hooks/use-live-announcer'
import { cn } from '@/lib/utils'
import { PickerHarnessNotices } from '../HarnessNotice'
import {
  isProviderInstancePickerReady,
  isProviderInstancePickerVisible,
  type ProviderInstanceEntry,
} from './lib/instances'
import { providerModelKey } from './lib/model-ordering'
import type { ModelPickerContentProps } from './lib/picker-props'
import {
  adjacentModelPickerProvider,
  allPickerRowKeys,
  FAVORITES_TAB,
  filterPickerModels,
  flattenPickerModels,
  LIST_CHROME_UNITS,
  type PickerTab,
  pickerRows,
  shouldIncludeModelPickerOption,
  shouldOfferModelPickerSetup,
  tallestTabUnits,
} from './lib/picker-rows'
import type { ProviderInstanceId } from './lib/types'
import { ModelListRow } from './ModelListRow'
import { ModelPickerList, type ModelPickerListHandle } from './ModelPickerList'
import { ModelPickerProviderNotices } from './ModelPickerProviderNotices'
import {
  LegacySectionRow,
  SubProviderSectionRow,
} from './ModelPickerSectionRow'
import { ModelPickerSidebar } from './ModelPickerSidebar'
import {
  modelPickerModelKey,
  modelPickerSubProviderSectionKey,
  parseModelPickerLegacySectionKey,
  parseModelPickerModelKey,
} from './modelPickerKeys'
import { pickerSearchKeys } from './pickerSearchKeys'
import { Combobox, ComboboxSearchInput } from './ui/combobox'
import {
  jumpLabel,
  MODEL_PICKER_JUMPS,
  usePickerShortcuts,
} from './usePickerShortcuts'

// viewport: phone chrome — the sm and max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, stacked columns, 16px text), not
// pane layout; see viewport-breakpoint-conformance.test.ts.

const NO_REASON = () => null
const NONE: ReadonlySet<ProviderInstanceId> = new Set()

function toggled<T>(set: ReadonlySet<T>, value: T): ReadonlySet<T> {
  const next = new Set(set)
  if (!next.delete(value)) next.add(value)
  return next
}

export function ModelPickerContent(props: ModelPickerContentProps) {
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
  const [searchQuery, setSearchQuery] = useState(initialQuery)
  const [searchHeight, setSearchHeight] = useState(0)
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

  const [selectedTab, setSelectedTab] = useState<PickerTab>(() =>
    isLocked ||
    showsMissingModel ||
    (activeEntry && needsSetup(activeEntry)) ||
    !flatModels.some((model) =>
      favorites.has(providerModelKey(model.instanceId, model.slug)),
    )
      ? activeInstanceId
      : FAVORITES_TAB,
  )
  // A harness that left the catalogue meanwhile takes its tab along.
  const tab =
    selectedTab === FAVORITES_TAB ||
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

  const focusSearchInput = () =>
    searchInputRef.current?.focus({ preventScroll: true })
  const handleSelectInstance = (next: PickerTab) => {
    setSelectedTab(next)
    highlightedRef.current = null
    // Focusing the search on touch raises the on-screen keyboard on every tap.
    if (window.matchMedia?.('(pointer: coarse)').matches) return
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
  const showSidebar = !isSearching && sidebarEntries.length > 0
  const reachableUnavailable = new Set(
    instanceEntries
      .filter(
        (entry) =>
          needsSetup(entry) ||
          (showsMissingModel && entry.instanceId === activeInstanceId),
      )
      .map((entry) => entry.instanceId),
  )

  const filteredModels = filterPickerModels({
    models: flatModels,
    query: searchQuery,
    tab,
    favorites,
    instanceOrder: instanceEntries.map((entry) => entry.instanceId),
  })
  const rows = pickerRows({
    models: filteredModels,
    tab,
    isSearching,
    favorites,
    subProviders:
      tab === FAVORITES_TAB ? undefined : subProvidersByInstance.get(tab),
    expandedLegacyInstances,
    expandedSubProviderKeys,
  })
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

  // Of the rows in sight: a tab's own harness, also before it has a model.
  const shownHarnesses = instanceEntries.filter((entry) =>
    isSearching || tab === FAVORITES_TAB
      ? rows.visibleModels.some(
          (model) => model.instanceId === entry.instanceId,
        )
      : entry.instanceId === tab,
  )

  /** What Enter or a click on a row does. */
  const activate = (key: string, additive: boolean) => {
    const legacyInstanceId = parseModelPickerLegacySectionKey(key)
    if (legacyInstanceId) {
      setExpandedLegacyInstances((set) => toggled(set, legacyInstanceId))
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
        disabledInstanceIds: new Set(lockedInstanceIds.keys()),
        selectableUnavailableInstanceIds: reachableUnavailable,
      })
      setSearchQuery('')
      handleSelectInstance(next)
      announce(
        next === FAVORITES_TAB
          ? 'Favorites'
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
    onFocusRail: () => {
      const sidebar = pickerContentRef.current?.querySelector(
        '[data-model-picker-sidebar]',
      )
      const button =
        sidebar?.querySelector<HTMLButtonElement>(
          'button[aria-pressed="true"]:not(:disabled)',
        ) ?? sidebar?.querySelector<HTMLButtonElement>('button:not(:disabled)')
      button?.focus()
      return button != null
    },
  })

  return (
    <div
      ref={pickerContentRef}
      className={cn(
        'relative flex flex-row overflow-hidden',
        props.docked
          ? 'w-screen max-w-90 max-sm:h-auto max-sm:min-h-64 max-sm:shrink-0 max-sm:grow max-sm:basis-64 max-sm:w-full max-sm:max-w-none'
          : 'max-h-(--picker-max-h) w-90 max-w-(--available-width,100%) max-sm:w-full',
        !props.docked &&
          (isSearching ? 'h-(--picker-h)' : 'min-h-(--picker-min-h)'),
      )}
      // Docked, the popup sets the height; a minimum here would overflow short windows.
      style={
        {
          // None is measured when it opened on a search.
          '--picker-h': searchHeight
            ? `${searchHeight}px`
            : 'var(--picker-min-h)',
          // By itself it sees to the room there is; docked, what is around it.
          '--picker-max-h':
            'min(calc(var(--spacing) * 86.5), var(--available-height, 100dvh))',
          '--picker-min-h': `min(calc(var(--spacing) * ${tallestTabUnits(flatModels, favorites, subProvidersByInstance) + LIST_CHROME_UNITS} + 1px), var(--picker-max-h))`,
        } as CSSProperties
      }
      data-model-picker-content
      data-model-tab={isSearching ? 'search' : tab}
    >
      <LiveRegion announcement={announcement} />
      {showSidebar ? (
        <ModelPickerSidebar
          selectedInstanceId={tab}
          onSelectInstance={handleSelectInstance}
          onFocusSearch={focusSearchInput}
          instanceEntries={sidebarEntries}
          onAddProvider={props.onAddProvider}
          selectableUnavailableInstanceIds={reachableUnavailable}
          disabledInstanceIds={
            isLocked ? new Set(lockedInstanceIds.keys()) : NONE
          }
          getDisabledInstanceTooltip={(entry) =>
            `${entry.displayName}: ${lockedInstanceIds.get(entry.instanceId) ?? ''}`
          }
        />
      ) : null}
      <Combobox<string, boolean>
        inline
        open
        virtualized
        // `true` marks the first match of what is typed only. Base UI's own
        // `'always'`, missing from the type, also marks it on opening, unless
        // there is a value: it would mark that one, wherever it is.
        autoHighlight={(isAsked ? 'always' : true) as boolean}
        items={allPickerRowKeys(flatModels, subProvidersByInstance)}
        filteredItems={rows.keys}
        filter={null}
        inputValue={searchQuery}
        multiple={onToggleModel !== undefined}
        value={
          onToggleModel
            ? [...selectedModelKeys]
            : isAsked
              ? null
              : activeModelKey
        }
        onItemHighlighted={(key, details) => {
          highlightedRef.current = typeof key === 'string' ? key : null
          if (details.reason === 'keyboard' && details.index >= 0)
            modelListRef.current?.scrollIndexIntoView(details.index)
        }}
        onValueChange={(value, details) => {
          const key = Array.isArray(value)
            ? (value.find((item) => !selectedModelKeys.has(item)) ??
              [...selectedModelKeys].find((item) => !value.includes(item)))
            : value
          if (typeof key === 'string')
            activate(
              key,
              'shiftKey' in details.event && details.event.shiftKey === true,
            )
        }}
      >
        <div
          className={cn(
            'flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-muted/40',
            showSidebar && 'border-l border-border/70',
          )}
        >
          <ComboboxSearchInput
            ref={searchInputRef}
            placeholder="Search models..."
            value={searchQuery}
            onChange={(event) => {
              if (!isSearching)
                setSearchHeight(pickerContentRef.current?.offsetHeight ?? 0)
              setSearchQuery(event.target.value)
            }}
            onKeyDown={onSearchKeyDown}
          />
          <ModelPickerList
            listRef={modelListRef}
            itemKeys={rows.keys}
            renderItem={(key, index) => {
              if (rows.legacy?.key === key)
                return (
                  <LegacySectionRow
                    index={index}
                    rowKey={key}
                    isExpanded={rows.legacy.isExpanded}
                  />
                )
              const section = rows.subProviders.get(key)
              if (section)
                return <SubProviderSectionRow index={index} section={section} />
              const model = modelByKey.get(key)
              if (!model) return null
              const jump = jumpKeys.indexOf(key)
              return (
                <ModelListRow
                  index={index}
                  model={model}
                  isFavorite={favorites.has(
                    providerModelKey(model.instanceId, model.slug),
                  )}
                  isSelected={selectedModelKeys.has(key)}
                  favoriteStarOnHover={tab === FAVORITES_TAB && !isSearching}
                  jumpLabel={jump >= 0 ? jumpLabel(jump) : null}
                  disabledReason={getModelDisabledReason(
                    model.instanceId,
                    model.slug,
                  )}
                  onToggleFavorite={props.onToggleFavorite}
                />
              )
            }}
          />
          <ModelPickerProviderNotices
            setupEntries={setupEntries}
            emptyLabel={
              tab === FAVORITES_TAB && !isSearching
                ? 'No favorites yet'
                : tab !== FAVORITES_TAB && props.loadingInstanceIds?.has(tab)
                  ? 'Loading models…'
                  : 'No models found'
            }
            onOpenProviderSetup={onOpenProviderSetup}
          />
          <PickerHarnessNotices
            harnesses={shownHarnesses.map((entry) => entry.harness)}
          />
          {props.listFooter}
        </div>
      </Combobox>
    </div>
  )
}
