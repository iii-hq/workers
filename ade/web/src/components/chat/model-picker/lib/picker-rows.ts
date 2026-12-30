/**
 * What the picker lists: which models a tab, the favorites or a search show,
 * in which order, and what is folded away. Pure; `ModelPickerContent` draws it.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */

import type { ConnectionKind } from '@/lib/provider-connection'
import { providerForModel } from '../../model-picker-presentation'
import {
  modelPickerAllModelsKey,
  modelPickerLegacySectionKey,
  modelPickerModelKey,
  modelPickerSubProviderSectionKey,
} from '../modelPickerKeys'
import type { ModelEsque } from '../providerIconUtils'
import {
  isProviderInstancePickerReady,
  type ProviderInstanceEntry,
} from './instances'
import { providerModelKey, sortProviderModelItems } from './model-ordering'
import { rankModelPickerSearch } from './model-search'
import {
  groupModelsBySubProvider,
  type ServerProviderSubProvider,
} from './sub-providers'
import type { ProviderInstanceId } from './types'

/** The favorites' tab. No harness can be called that: ids have no colon. */
export const FAVORITES_TAB = ':favorites'

export type PickerTab = ProviderInstanceId | typeof FAVORITES_TAB

export interface ModelPickerItem {
  slug: string
  name: string
  shortName?: string
  subProvider?: string
  /** Who serves it, also where its name alone says which it is. */
  provider?: string
  paidBy?: ConnectionKind
  maker?: string
  providerIcon?: string
  badge?: 'new'
  isLegacy: boolean
  isUnavailable: boolean
  isFixed: boolean
  instanceId: ProviderInstanceId
  entry: ProviderInstanceEntry
}

/** The chat's harness and model. */
export interface ActiveModel {
  instanceId: ProviderInstanceId
  model: string
}

export type ModelOptionsByInstance = ReadonlyMap<
  ProviderInstanceId,
  ReadonlyArray<ModelEsque>
>

/** A harness that is not ready lists nothing but the chat's own missing model. */
export function shouldIncludeModelPickerOption(
  entry: ProviderInstanceEntry,
  option: ModelEsque,
  active: ActiveModel,
): boolean {
  if (isProviderInstancePickerReady(entry)) return true
  return (
    entry.enabled &&
    entry.instanceId === active.instanceId &&
    option.slug === active.model &&
    option.isUnavailable === true
  )
}

export function shouldOfferModelPickerSetup(
  entry: ProviderInstanceEntry,
  options: ReadonlyArray<ModelEsque>,
): boolean {
  return (
    entry.enabled &&
    entry.status !== 'disabled' &&
    (!isProviderInstancePickerReady(entry) ||
      !entry.installed ||
      entry.snapshot.signedOut ||
      (entry.snapshot.message !== undefined &&
        !options.some((option) => !option.isUnavailable)))
  )
}

export function adjacentModelPickerProvider(input: {
  entries: ReadonlyArray<ProviderInstanceEntry>
  selected: PickerTab
  direction: 1 | -1
  disabledInstanceIds: ReadonlySet<ProviderInstanceId>
  selectableUnavailableInstanceIds: ReadonlySet<ProviderInstanceId>
  /** Off for a look where they have no tab of their own. */
  withFavorites?: boolean
}): PickerTab {
  const providers: PickerTab[] = [
    ...(input.withFavorites === false ? [] : [FAVORITES_TAB as PickerTab]),
    ...input.entries
      .filter(
        (entry) =>
          !input.disabledInstanceIds.has(entry.instanceId) &&
          (isProviderInstancePickerReady(entry) ||
            input.selectableUnavailableInstanceIds.has(entry.instanceId)),
      )
      .map((entry) => entry.instanceId),
  ]
  const index = providers.indexOf(input.selected)
  if (index < 0)
    return providers.at(input.direction === 1 ? 0 : -1) ?? FAVORITES_TAB
  return (
    providers[
      (index + input.direction + providers.length) % providers.length
    ] ?? FAVORITES_TAB
  )
}

/** Every harness's models that can be shown, each once. */
export function flattenPickerModels(
  entries: ReadonlyArray<ProviderInstanceEntry>,
  optionsByInstance: ModelOptionsByInstance,
  active: ActiveModel,
): ModelPickerItem[] {
  const seen = new Set<string>()
  return entries.flatMap((entry) =>
    (optionsByInstance.get(entry.instanceId) ?? []).flatMap((model) => {
      const key = modelPickerModelKey(entry.instanceId, model.slug)
      if (
        seen.has(key) ||
        !shouldIncludeModelPickerOption(entry, model, active)
      )
        return []
      seen.add(key)
      return [
        {
          slug: model.slug,
          name: model.name,
          ...(model.shortName ? { shortName: model.shortName } : {}),
          ...(model.subProvider ? { subProvider: model.subProvider } : {}),
          ...(model.provider ? { provider: model.provider } : {}),
          ...(model.paidBy ? { paidBy: model.paidBy } : {}),
          ...(model.maker ? { maker: model.maker } : {}),
          ...(model.providerIcon ? { providerIcon: model.providerIcon } : {}),
          ...(model.badge ? { badge: model.badge } : {}),
          isLegacy: model.isLegacy === true,
          isUnavailable: model.isUnavailable === true,
          isFixed: model.isFixed === true,
          instanceId: entry.instanceId,
          entry,
        },
      ]
    }),
  )
}

// Rendered heights in `--spacing` units. Each look adds what stands around them.
const ROW_UNITS = 8
const SUB_PROVIDER_ROW_UNITS = 11
const ROW_SEPARATOR_UNITS = 0.5

/** Fit the tallest tab, so switching tabs never resizes the popup and moves the rail under the cursor. */
export function tallestTabUnits(
  models: ReadonlyArray<ModelPickerItem>,
  favorites: ReadonlySet<string>,
  subProvidersByInstance: ReadonlyMap<
    ProviderInstanceId,
    ReadonlyArray<ServerProviderSubProvider>
  >,
): number {
  const unitsByTab = new Map<PickerTab, number>()
  const addRow = (tab: PickerTab, units = ROW_UNITS) => {
    const before = unitsByTab.get(tab)
    unitsByTab.set(
      tab,
      before === undefined ? units : before + ROW_SEPARATOR_UNITS + units,
    )
  }
  const tabsWithLegacyRow = new Set<ProviderInstanceId>()
  for (const model of models) {
    const isFavorite = favorites.has(
      providerModelKey(model.instanceId, model.slug),
    )
    const units = model.subProvider ? SUB_PROVIDER_ROW_UNITS : ROW_UNITS
    if (isFavorite) addRow(FAVORITES_TAB, units)
    if (model.isLegacy && !isFavorite) {
      tabsWithLegacyRow.add(model.instanceId)
      continue
    }
    const hasHeading = subProvidersByInstance
      .get(model.instanceId)
      ?.some((subProvider) => subProvider.name === model.subProvider)
    addRow(model.instanceId, hasHeading ? ROW_UNITS : units)
  }
  for (const instanceId of tabsWithLegacyRow) addRow(instanceId)
  for (const [instanceId, subProviders] of subProvidersByInstance)
    for (const _subProvider of subProviders) addRow(instanceId)
  return Math.max(0, ...unitsByTab.values())
}

/** The models of the open tab, or of a search over all of them, in their order. */
export function filterPickerModels(input: {
  models: ReadonlyArray<ModelPickerItem>
  query: string
  tab: PickerTab
  favorites: ReadonlySet<string>
  instanceOrder: ReadonlyArray<ProviderInstanceId>
}): ModelPickerItem[] {
  const { models, query, tab, favorites, instanceOrder } = input
  const isFavorite = (model: ModelPickerItem) =>
    favorites.has(providerModelKey(model.instanceId, model.slug))
  if (query.trim())
    return rankModelPickerSearch(models, query, (model) => ({
      name: model.name,
      slug: model.slug,
      ...(model.shortName ? { shortName: model.shortName } : {}),
      // Found by who serves or made it, whatever its id says.
      subProvider: model.subProvider ?? model.provider,
      driverKind: model.entry.driverKind,
      providerDisplayName: model.entry.displayName,
      isFavorite: isFavorite(model),
    }))
  return sortProviderModelItems(
    models.filter((model) =>
      tab === FAVORITES_TAB ? isFavorite(model) : model.instanceId === tab,
    ),
    {
      favoriteModelKeys: favorites,
      groupFavorites: tab !== FAVORITES_TAB,
      instanceOrder: tab === FAVORITES_TAB ? instanceOrder : [],
    },
  )
}

export const providerIdOf = (model: ModelPickerItem) =>
  model.maker ?? providerForModel(model.slug)

/** By provider and else as they are; what has none, such as a fixed row, leads. */
export const sortByProvider = (models: ReadonlyArray<ModelPickerItem>) =>
  [...models].sort(
    (a, b) =>
      (a.provider ?? '').localeCompare(b.provider ?? '', 'en') ||
      // Two can have one name.
      (a.provider
        ? (providerIdOf(a) ?? '').localeCompare(providerIdOf(b) ?? '', 'en')
        : 0),
  )

/** Unfolded, the older models stand with the others of their provider. */
export function withOlderAmongTheirs(rows: PickerRows): PickerRows {
  if (!rows.legacy?.isExpanded) return rows
  const visibleModels = sortByProvider(rows.visibleModels)
  return {
    ...rows,
    visibleModels,
    keys: [...visibleModels.map(keyOf), rows.legacy.key],
  }
}

export interface SubProviderSection {
  key: string
  name: string
  unavailableReason?: string | undefined
  /** Under it. */
  models: ReadonlyArray<ModelPickerItem>
  /** With those that stand among the top ones. */
  count: number
  isExpanded: boolean
}

export interface PickerRows {
  /** Every row in order: models, a backend's heading, the older models' fold. */
  keys: string[]
  /** The models among them, for the numbers. */
  visibleModels: ModelPickerItem[]
  legacy: { key: string; isExpanded: boolean } | null
  /** After the top models of a long list: the way to all of them. */
  all: { key: string; isExpanded: boolean; count: number } | null
  subProviders: ReadonlyMap<string, SubProviderSection>
}

const keyOf = (model: ModelPickerItem) =>
  modelPickerModelKey(model.instanceId, model.slug)

/**
 * The rows of what `filterPickerModels` gave. Search and favorites stay flat.
 * A harness whose models run on several backends lists each as a collapsible
 * heading; another one folds its older models away, but not a starred one.
 */
export function pickerRows(
  input: Parameters<typeof wholeList>[0] & {
    /** The first rows of a harness's long list, see `topModels`. */
    top: ReadonlyArray<ModelPickerItem> | null
    isAllExpanded: boolean
  },
): PickerRows {
  const { models, tab, top } = input
  if (!top) return wholeList(input)
  const all = {
    key: modelPickerAllModelsKey(tab),
    isExpanded: input.isAllExpanded,
    count: models.length,
  }
  const rest = all.isExpanded
    ? wholeList({
        ...input,
        models: models.filter((model) => !top.includes(model)),
      })
    : null
  return {
    // The row stays where it is, and the others come under it.
    keys: [...top.map(keyOf), all.key, ...(rest?.keys ?? [])],
    visibleModels: [...top, ...(rest?.visibleModels ?? [])],
    legacy: rest?.legacy ?? null,
    all,
    subProviders: new Map(
      [...(rest?.subProviders ?? [])].map(([key, section]) => [
        key,
        {
          ...section,
          count: models.filter(
            ({ subProvider }) => subProvider === section.name,
          ).length,
        },
      ]),
    ),
  }
}

function wholeList(input: {
  models: ReadonlyArray<ModelPickerItem>
  tab: PickerTab
  isSearching: boolean
  favorites: ReadonlySet<string>
  subProviders: ReadonlyArray<ServerProviderSubProvider> | undefined
  expandedLegacyInstances: ReadonlySet<ProviderInstanceId>
  expandedSubProviderKeys: ReadonlySet<string>
}): PickerRows {
  const { models, tab } = input
  const flat: PickerRows = {
    keys: models.map(keyOf),
    visibleModels: [...models],
    legacy: null,
    all: null,
    subProviders: new Map(),
  }
  if (input.isSearching || tab === FAVORITES_TAB) return flat

  if (input.subProviders) {
    const { ungrouped, groups } = groupModelsBySubProvider(
      models,
      input.subProviders,
      (model) => model.subProvider,
    )
    const sections = groups.map(({ subProvider, models: grouped }) => {
      const key = modelPickerSubProviderSectionKey(tab, subProvider.name)
      return {
        key,
        name: subProvider.name,
        unavailableReason: subProvider.unavailableReason,
        models: grouped,
        count: grouped.length,
        isExpanded: input.expandedSubProviderKeys.has(key),
      }
    })
    const shownIn = (section: SubProviderSection) =>
      section.isExpanded ? section.models : []
    return {
      keys: [
        ...ungrouped.map(keyOf),
        ...sections.flatMap((section) => [
          section.key,
          ...shownIn(section).map(keyOf),
        ]),
      ],
      visibleModels: [...ungrouped, ...sections.flatMap(shownIn)],
      legacy: null,
      all: null,
      subProviders: new Map(sections.map((section) => [section.key, section])),
    }
  }

  const isOlder = (model: ModelPickerItem) =>
    model.isLegacy &&
    !input.favorites.has(providerModelKey(model.instanceId, model.slug))
  const older = models.filter(isOlder)
  if (older.length === 0) return flat
  const legacy = {
    key: modelPickerLegacySectionKey(tab),
    isExpanded: input.expandedLegacyInstances.has(tab),
  }
  const visibleModels = [
    ...models.filter((model) => !isOlder(model)),
    ...(legacy.isExpanded ? older : []),
  ]
  return {
    // The toggle trails the list, so expanding it reveals older models above it.
    keys: [...visibleModels.map(keyOf), legacy.key],
    visibleModels,
    legacy,
    all: null,
    subProviders: new Map(),
  }
}

/** Every row there can be, for the combobox to know its items by. */
export function allPickerRowKeys(
  models: ReadonlyArray<ModelPickerItem>,
  subProvidersByInstance: ReadonlyMap<
    ProviderInstanceId,
    ReadonlyArray<ServerProviderSubProvider>
  >,
): string[] {
  const older = models.filter((model) => model.isLegacy)
  return [
    ...models.map(keyOf),
    ...new Set(
      models.map((model) => modelPickerAllModelsKey(model.instanceId)),
    ),
    ...new Set(
      older.map((model) => modelPickerLegacySectionKey(model.instanceId)),
    ),
    ...[...subProvidersByInstance].flatMap(([instanceId, subProviders]) =>
      subProviders.map(({ name }) =>
        modelPickerSubProviderSectionKey(instanceId, name),
      ),
    ),
  ]
}
