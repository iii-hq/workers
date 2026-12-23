import {
  Check,
  ChevronRight,
  GripVertical,
  LayoutGrid,
  Plus,
  Search,
} from '@iii-workers/icons'
import {
  type DragControls,
  Reorder,
  useDragControls,
  useReducedMotion,
} from 'motion/react'
import {
  type KeyboardEvent,
  type PointerEvent,
  type ReactNode,
  useEffect,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import { Pressable } from '@/components/ui/Pressable'
import { useHeldFavorites } from '@/hooks/use-favorite-models'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import type { ProviderListEntry } from '@/lib/models-catalog'
import {
  isPinned,
  movePinnedModel,
  type PinnedModel,
} from '@/lib/pinned-models'
import { accountOf, useProviderAccounts } from '@/lib/provider-accounts'
import { connectionKindOf } from '@/lib/provider-connection'
import { cn } from '@/lib/utils'
import {
  type ModelId,
  type ModelOption,
  type ReasoningEffortOption,
  SPEED_STANDARD,
  type SpeedLevel,
  type SpeedOption,
  type ThinkingLevel,
} from '@/types/chat'
import { FavoriteStar } from './FavoriteStar'
import { ModelIdentityMeta, modelIdentityTitle } from './ModelIdentity'
import { ModelMark } from './ModelMark'
import {
  AUTOMATIC_ROW,
  automaticMatches,
  buildProviderGroups,
  filterWordsOf,
  flattenSearchGroups,
  type ModelPickerAutomatic,
  modellessCandidates,
  providerGroupState,
  useModellessProviders,
} from './model-picker-catalog'
import {
  formatEffortLabel,
  formatModelLabel,
  modelNameFromId,
  providerForModel,
  providerName,
} from './model-picker-presentation'
import { ProviderIcon } from './ProviderIcon'
import { ReasoningEffortSlider } from './ReasoningEffortSlider'
import { SpeedControl } from './SpeedControl'
import { XaiDiscoveryStatus } from './XaiDiscoveryStatus'

/** The chord the composer listens for; the footer spells it. */
export const CYCLE_EFFORT_BINDING = 'Mod+Shift+/'

const NAV_KEYS = ['ArrowDown', 'ArrowUp', 'Home', 'End', 'Enter', 'Escape']

interface PinnedModelMenuProps {
  value: ModelId | null
  options: ModelOption[]
  providers: ProviderListEntry[]
  pinned: PinnedModel[]
  /** See `FavoriteModels.listed`; defaults to `pinned`. */
  listed?: PinnedModel[]
  thinkingLevel: ThinkingLevel
  /** The effort levels the selected model offers; fewer than two = fixed. */
  efforts: ReasoningEffortOption[]
  /** The selected model's speed tiers; empty hides the Speed switch. */
  speeds?: SpeedOption[]
  speed?: SpeedLevel
  /** Absent hides the Speed switch (pickers that configure no sends). */
  onSpeedChange?: (next: SpeedLevel) => void
  disabled?: boolean
  loading?: boolean
  /** Pick a model; `effort` is the favorite's, `undefined` lets the picker remember. */
  onSelect: (id: ModelId, effort: ThinkingLevel | undefined) => void
  onThinkingLevelChange: (next: ThinkingLevel) => void
  /** The favorites in a new order. */
  onPinnedChange: (next: PinnedModel[]) => void
  /** Star a model, or take its star away. */
  onToggleFavorite: (id: ModelId) => void
  /** The row that stores no model, ahead of the favorites and the search results. */
  automatic?: ModelPickerAutomatic
  /** Whether the Automatic row is the selection; defaults to `value == null`. A stored id the
   *  options do not list reaches the menu as a null `value` but is not automatic. */
  automaticSelected?: boolean
  /** Open a provider's configuration; absent hides the Configure links. */
  onConfigureProvider?: (providerId: string) => void
  /** Open the registry page; absent hides the footer's Add provider. */
  onAddProvider?: () => void
  /** Open the library dialog (Manage models): every model by provider, with
   *  the favorites above them. */
  onEdit?: () => void
  /** Put the caret in the search on mount (the dropdown does). */
  autoFocusSearch?: boolean
  /** The effort row; false when the chat's harness takes no effort (chat harnesses D10). */
  showReasoningEffort?: boolean
  /** The chat's model while its provider is missing from the catalog (a
   *  restart, a dropped connection): it leads the list, checked and not
   *  pickable, so the menu never reads as if the chat had no model. */
  unavailableValue?: ModelId | null
}

/** The favorites in a new order of ids; ids the list does not hold are dropped. */
export function reorderPinned(
  list: readonly PinnedModel[],
  ids: readonly ModelId[],
): PinnedModel[] {
  const byId = new Map(list.map((entry) => [entry.id, entry]))
  return ids.flatMap((id) => {
    const entry = byId.get(id)
    return entry ? [entry] : []
  })
}

/**
 * The grip on a favorite's row: drag it to move the row (the list slides
 * out of the way), or use the arrow keys, Home and End.
 */
function PinnedGrip({
  label,
  controls,
  onStep,
}: {
  label: string
  controls: DragControls
  onStep: (direction: 'up' | 'down' | 'first' | 'last') => void
}) {
  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    const step =
      event.key === 'ArrowUp'
        ? 'up'
        : event.key === 'ArrowDown'
          ? 'down'
          : event.key === 'Home'
            ? 'first'
            : event.key === 'End'
              ? 'last'
              : null
    if (!step) return
    event.preventDefault()
    event.stopPropagation()
    onStep(step)
  }
  return (
    <Button
      type="button"
      variant="quiet"
      size="icon"
      aria-label={`Move ${label}`}
      title="Drag, or use the arrow keys"
      onPointerDown={(event: PointerEvent<HTMLButtonElement>) => {
        event.preventDefault()
        controls.start(event)
      }}
      onKeyDown={onKeyDown}
      className="cursor-grab touch-none active:cursor-grabbing"
    >
      <GripVertical aria-hidden className="size-4" />
    </Button>
  )
}

/** One favorite's row, draggable by its grip; the list animates around it. */
function PinnedRow({
  id,
  label,
  reduceMotion,
  onStep,
  children,
}: {
  id: ModelId
  label: string
  reduceMotion: boolean
  onStep: (direction: 'up' | 'down' | 'first' | 'last') => void
  children: ReactNode
}) {
  const controls = useDragControls()
  const [dragging, setDragging] = useState(false)
  return (
    <Reorder.Item
      as="div"
      value={id}
      dragListener={false}
      dragControls={controls}
      onDragStart={() => setDragging(true)}
      onDragEnd={() => setDragging(false)}
      layout={reduceMotion ? undefined : true}
      transition={{
        layout: reduceMotion
          ? { duration: 0 }
          : { duration: 0.18, ease: [0.2, 0, 0, 1] },
      }}
      whileDrag={reduceMotion ? undefined : { scale: 1.01 }}
      className={cn(
        'relative flex items-center',
        dragging && 'z-10 rounded-lg bg-panel-raised shadow-raised',
      )}
    >
      <PinnedGrip label={label} controls={controls} onStep={onStep} />
      {children}
    </Reorder.Item>
  )
}

/** One navigable row: arrows walk these, Enter picks the active one. A
 *  model can sit in the favorites AND under All models, so the key — not
 *  the model id — names the row. */
interface NavRow {
  key: string
  id: ModelId
  effort: ThinkingLevel | undefined
}

/**
 * The composer's model menu: a search, the favorites (drag the grip to
 * reorder, the current one checked, each with the effort it was last used
 * at), a collapsible All models section with the whole catalog grouped
 * under each provider's mark and name, the effort slider for the current
 * model, and a footer with Manage models (the library dialog) and Add
 * provider (the registry page). Every row ends in a star that makes it a
 * favorite. All models opens collapsed under the favorites and
 * expanded when there are none, so the favorites come first and the catalog
 * is one click away. Typing searches the whole catalog: the list becomes every
 * matching model grouped by provider, with a Configure link per provider.
 */
export function PinnedModelMenu({
  value,
  options,
  providers,
  pinned,
  listed = pinned,
  thinkingLevel,
  efforts,
  speeds = [],
  speed = SPEED_STANDARD,
  onSpeedChange,
  disabled,
  loading,
  onSelect,
  onThinkingLevelChange,
  onPinnedChange,
  onToggleFavorite,
  automatic,
  automaticSelected,
  onConfigureProvider,
  onAddProvider,
  onEdit,
  autoFocusSearch = true,
  showReasoningEffort = true,
  unavailableValue,
}: PinnedModelMenuProps) {
  const ctx = useConversationsCtxOptional()
  const accounts = useProviderAccounts()
  const [filter, setFilter] = useState('')
  const [activeIndex, setActiveIndex] = useState<number | null>(null)
  const listRef = useRef<HTMLDivElement>(null)
  const favorites = useHeldFavorites({
    pinned,
    listed,
    arrange: onPinnedChange,
    options,
  })
  const allModelsRef = useRef<HTMLButtonElement>(null)
  const reduceMotion = useReducedMotion() ?? false
  const optionsById = new Map(options.map((option) => [option.id, option]))
  const providerById = new Map(
    providers.map((provider) => [provider.id, provider]),
  )
  const providerOf = (id: ModelId) =>
    providerById.get(providerForModel(id) ?? '')
  const providerLabelOf = (id: ModelId) => {
    const providerId = providerForModel(id)
    return providerName(providerId, providerOf(id)?.display_name) ?? ''
  }
  const selectable = (id: ModelId) => {
    const group = providerGroupState(
      { label: providerForModel(id) ?? '—', options: [] },
      providerOf(id),
    )
    return !group.unavailable
  }

  const words = filterWordsOf(filter)
  const searching = words.length > 0
  // A typed filter is a question about every model, not about the favorites:
  // the list becomes the catalog, grouped by provider.
  const showCatalog = searching
  const modelless = useModellessProviders(
    modellessCandidates(providers, options),
  )
  const groups = showCatalog
    ? buildProviderGroups({ options, providers, modelless, words })
    : []
  // All models: the same grouped catalog, unfiltered, under the favorites.
  const allGroups = showCatalog
    ? []
    : buildProviderGroups({ options, providers, modelless, words: [] })

  // The current model is always in the favorites list: when it is not one
  // of them (an agent profile picked it, say) it leads them, unstarred.
  const favoriteRows: Array<{
    id: ModelId
    effort: ThinkingLevel | undefined
    pinned: boolean
  }> = showCatalog
    ? []
    : [
        ...(value && optionsById.has(value) && !isPinned(favorites.shown, value)
          ? [{ id: value, effort: undefined, pinned: false }]
          : []),
        ...favorites.shown
          .filter((entry) => optionsById.has(entry.id))
          .map((entry) => ({
            id: entry.id,
            effort: entry.effort,
            pinned: true,
          })),
      ]
  const favoritesEmpty = favoriteRows.length === 0
  // Collapsed under the favorites; open from the start while nothing is
  // starred, so the menu always opens on models to choose from.
  const [allModelsOpen, setAllModelsOpen] = useState(pinned.length === 0)
  const showAllModels = !showCatalog && allGroups.length > 0

  const automaticRow = automaticMatches(automatic, words)
    ? automatic
    : undefined
  const automaticRows: NavRow[] = automaticRow
    ? [{ key: AUTOMATIC_ROW, id: '', effort: undefined }]
    : []

  const catalogRows = (list: typeof groups, prefix: string): NavRow[] =>
    list.flatMap((group) =>
      providerGroupState(group, providerById.get(group.label)).catalogIsUsable
        ? group.options.map((option) => ({
            key: `${prefix}${option.id}`,
            id: option.id,
            effort: undefined,
          }))
        : [],
    )
  const navRows: NavRow[] = showCatalog
    ? [...automaticRows, ...catalogRows(groups, '')]
    : [
        ...automaticRows,
        ...favoriteRows.map((row) => ({
          key: `fav:${row.id}`,
          id: row.id,
          effort: row.effort,
        })),
        ...(showAllModels && allModelsOpen
          ? catalogRows(allGroups, 'all:')
          : []),
      ]
  const navKeys = navRows.map((row) => row.key)
  // Unpinned by default the highlight follows the current model's first row.
  const resolvedActiveIndex =
    activeIndex ??
    Math.max(0, value ? navRows.findIndex((row) => row.id === value) : 0)
  const activeRow = navRows[Math.min(resolvedActiveIndex, navRows.length - 1)]
  const activeKey = activeRow?.key

  useEffect(() => {
    if (!activeKey) return
    listRef.current
      ?.querySelector(`[data-model-row="${CSS.escape(activeKey)}"]`)
      ?.scrollIntoView({ block: 'nearest' })
  }, [activeKey])

  const toggleAllModels = () => {
    const next = !allModelsOpen
    setAllModelsOpen(next)
    setActiveIndex(null)
    // Opening scrolls the section to the top of the list, so the models it
    // reveals are in view rather than below the fold.
    if (next) {
      window.requestAnimationFrame(() =>
        allModelsRef.current?.scrollIntoView({
          block: 'start',
          behavior: reduceMotion ? 'auto' : 'smooth',
        }),
      )
    }
  }

  const pick = (id: ModelId, effort: ThinkingLevel | undefined) => {
    if (disabled || loading || !selectable(id)) return
    // The chat's own model is at the chat's effort, whatever its favorite says.
    onSelect(id, id === value ? thinkingLevel : effort)
  }

  const pickRow = (row: NavRow) => {
    if (row.key !== AUTOMATIC_ROW) pick(row.id, row.effort)
    else if (!disabled && !loading) automaticRow?.onSelect()
  }

  const onSearchKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (!NAV_KEYS.includes(event.key)) return
    if (event.key === 'Escape') {
      if (filter === '') return
      event.preventDefault()
      event.stopPropagation()
      setFilter('')
      setActiveIndex(null)
      return
    }
    event.preventDefault()
    event.stopPropagation()
    if (event.key === 'Enter') {
      if (activeRow) pickRow(activeRow)
      return
    }
    if (event.key === 'Home' || event.key === 'End') {
      setActiveIndex(event.key === 'Home' ? 0 : navRows.length - 1)
      return
    }
    if (navRows.length === 0) return
    const step = event.key === 'ArrowDown' ? 1 : -1
    setActiveIndex(
      (Math.min(resolvedActiveIndex, navRows.length - 1) +
        step +
        navRows.length) %
        navRows.length,
    )
  }

  // The hovered row takes the hover wash, the chosen one the selected fill
  // (one step darker under the pointer), so the two never read as two
  // selections.
  const rowClass = (key: string, id: ModelId) =>
    id === value
      ? key === activeKey
        ? 'bg-surface-active'
        : 'bg-surface-selected'
      : key === activeKey
        ? 'bg-surface-hover'
        : undefined

  /**
   * The select button of a row, the same everywhere in the menu: mark,
   * name, who serves it and how it is paid for (and which account, when
   * the provider has several), the effort (favorites) and the check.
   * GPT-5.5 through OpenAI (an API key) and through Codex (the
   * subscription) read as two.
   */
  const renderSelect = (
    key: string,
    id: ModelId,
    rowEffort: ThinkingLevel | undefined,
  ) => {
    const option = optionsById.get(id)
    if (!option) return null
    const current = id === value
    const provider = providerOf(id)
    const providerId = providerForModel(id)
    const label = providerLabelOf(id)
    const account = accountOf(accounts, providerId)
    const effort = current ? thinkingLevel : rowEffort
    const effortLabel =
      effort === undefined || !showReasoningEffort
        ? ''
        : effort === 'default'
          ? 'Default'
          : formatEffortLabel(effort)
    return (
      <Pressable
        id={`model-option-${key}`}
        data-model-option={id}
        data-model-row={key}
        disabled={disabled || !selectable(id)}
        aria-pressed={current}
        onClick={() => pick(id, rowEffort)}
        onMouseEnter={() => setActiveIndex(navKeys.indexOf(key))}
        title={modelIdentityTitle({
          modelLabel: formatModelLabel(option.label),
          providerLabel: label || null,
          kind: connectionKindOf(providerId, provider, account),
          account,
        })}
        className="flex h-10 min-w-0 flex-1 items-center gap-2.5 rounded-md text-left disabled:opacity-40"
      >
        <ModelMark
          modelId={id}
          modelLabel={option.label}
          providerIconSvg={provider?.icon_svg}
          providerLabel={label}
          providerId={providerForModel(id)}
          className="text-ink-faint"
        />
        <span className="min-w-0 truncate">
          {formatModelLabel(option.label)}
        </span>
        <ModelIdentityMeta
          providerId={providerId}
          providerLabel={label || null}
          provider={provider}
          account={account}
          accountStyle="dot"
        />
        {effortLabel ? (
          <span className="ml-auto shrink-0 text-ink-faint">{effortLabel}</span>
        ) : null}
        <span
          className={cn(
            'flex size-6 shrink-0 items-center justify-center',
            !effortLabel && 'ml-auto',
          )}
        >
          {current ? <Check className="size-4 text-ink" aria-hidden /> : null}
        </span>
      </Pressable>
    )
  }

  const renderStar = (key: string, id: ModelId) => {
    const starred = isPinned(pinned, id)
    return (
      <FavoriteStar
        label={formatModelLabel(optionsById.get(id)?.label ?? id)}
        starred={starred}
        active={key === activeKey}
        disabled={disabled}
        onToggle={() => {
          setActiveIndex(navKeys.indexOf(key))
          favorites.hold()
          onToggleFavorite(id)
        }}
      />
    )
  }

  /** The catalog under each provider's mark and name — the search results
   *  and the All models section; `prefix` keys the rows apart. */
  const renderGroups = (list: typeof groups, prefix: string) =>
    list.map((group) => {
      const provider = providerById.get(group.label)
      const state = providerGroupState(group, provider)
      return (
        <section
          key={group.label}
          aria-label={state.providerLabel}
          data-provider-group={group.label}
          className="pt-1.5 first:pt-0"
        >
          {/* The group label: the provider's mark and its own
 name (`Anthropic`, `Claude Code`),
 so the same model family under two credentials
 reads as two. */}
          <div className="flex h-8 items-center justify-between gap-3 px-2">
            <h3 className="flex min-w-0 items-center gap-2 text-xs font-medium text-ink-faint">
              <ProviderIcon
                iconSvg={provider?.icon_svg}
                label={state.providerLabel}
                providerId={group.label}
                className="text-ink-faint"
              />
              <span className="min-w-0 truncate">{state.providerLabel}</span>
            </h3>
            {(state.configured || state.catalogIsUsable) &&
            onConfigureProvider ? (
              <Button
                type="button"
                variant="quiet"
                size="xs"
                onClick={() => onConfigureProvider(group.label)}
                className="-mr-2"
              >
                Configure
              </Button>
            ) : null}
          </div>
          {group.label === 'xai' && provider?.discovery ? (
            <XaiDiscoveryStatus
              status={provider.discovery}
              onRetry={ctx ? () => ctx.refreshModels('xai') : undefined}
              unavailable={provider.available === false}
            />
          ) : null}
          {!state.catalogIsUsable &&
          !state.configured &&
          onConfigureProvider ? (
            <Pressable
              disabled={disabled}
              onClick={() => onConfigureProvider(group.label)}
              className="flex h-10 w-full min-w-0 items-center gap-3 rounded-md px-2 text-left text-ink hover:bg-surface-hover focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-40"
            >
              <span className="min-w-0 flex-1 truncate">
                Configure provider
              </span>
              <ChevronRight
                className="size-4 shrink-0 text-ink-faint"
                aria-hidden
              />
            </Pressable>
          ) : state.catalogIsUsable ? (
            group.options.map((option) => (
              <div
                key={option.id}
                className={cn(
                  'group/model-row flex h-10 shrink-0 items-center rounded-md px-2 transition-colors duration-100',
                  rowClass(`${prefix}${option.id}`, option.id),
                )}
              >
                {renderSelect(`${prefix}${option.id}`, option.id, undefined)}
                {renderStar(`${prefix}${option.id}`, option.id)}
              </div>
            ))
          ) : group.label === 'xai' && provider?.discovery ? null : (
            <div className="px-2 py-2 text-ink-faint">
              {state.unavailable
                ? 'Provider not loaded.'
                : (provider?.credential_error ??
                  (state.configured
                    ? 'No models with this key. Configure to check it.'
                    : 'No models available.'))}
            </div>
          )}
        </section>
      )
    })

  /** A search: one flat list of rows that each name their provider, so
   *  the results scan the way the favorites do; a provider that still
   *  needs setup gets one Configure row. */
  const searchRows = flattenSearchGroups(groups, providers)
  const renderSearch = () =>
    searchRows.map((row) => {
      if (row.kind === 'model') {
        return (
          <div
            key={row.option.id}
            className={cn(
              'group/model-row flex h-10 shrink-0 items-center rounded-md px-2 transition-colors duration-100',
              rowClass(row.option.id, row.option.id),
            )}
          >
            {renderSelect(row.option.id, row.option.id, undefined)}
            {renderStar(row.option.id, row.option.id)}
          </div>
        )
      }
      const provider = providerById.get(row.providerId)
      const label = providerName(row.providerId, provider?.display_name) ?? ''
      if (row.kind === 'notice' && provider?.discovery) {
        return (
          <XaiDiscoveryStatus
            key={`notice:${row.providerId}`}
            status={provider.discovery}
            onRetry={ctx ? () => ctx.refreshModels('xai') : undefined}
            unavailable={provider.available === false}
            flat
          />
        )
      }
      if (!onConfigureProvider) return null
      return (
        <Pressable
          key={`configure:${row.providerId}`}
          data-configure-provider={row.providerId}
          disabled={disabled}
          onClick={() => onConfigureProvider(row.providerId)}
          className="flex h-10 w-full min-w-0 shrink-0 items-center gap-2.5 rounded-md px-2 text-left text-ink hover:bg-surface-hover focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-40"
        >
          <ProviderIcon
            iconSvg={provider?.icon_svg}
            label={label}
            providerId={row.providerId}
            className="text-ink-faint"
          />
          <span className="min-w-0 flex-1 truncate">Configure {label}</span>
          <ChevronRight
            className="size-4 shrink-0 text-ink-faint"
            aria-hidden
          />
        </Pressable>
      )
    })

  /** The chat's model while its provider is missing: named, checked and
   *  marked unavailable; the chat stays on it until someone picks another. */
  const renderUnavailable = () => {
    if (!unavailableValue || showCatalog) return null
    const providerId = providerForModel(unavailableValue)
    const provider = providerOf(unavailableValue)
    const label = providerLabelOf(unavailableValue)
    const name = modelNameFromId(unavailableValue)
    return (
      <div
        data-model-unavailable={unavailableValue}
        title={`${name} via ${label}: the provider is not responding. This chat stays on it.`}
        className="flex h-10 shrink-0 items-center rounded-md bg-surface-selected pr-2"
      >
        <span className="size-8 shrink-0" aria-hidden />
        <span className="flex min-w-0 flex-1 items-center gap-2.5">
          <ModelMark
            modelId={unavailableValue}
            modelLabel={name}
            providerIconSvg={provider?.icon_svg}
            providerLabel={label}
            providerId={providerId}
            className="text-ink-faint"
          />
          <span className="min-w-0 truncate">{name}</span>
          <ModelIdentityMeta
            providerId={providerId}
            providerLabel={label || null}
            provider={provider}
            account={accountOf(accounts, providerId)}
            accountStyle="dot"
          />
          <span className="ml-auto shrink-0 text-warn">Unavailable</span>
          <span className="flex size-6 shrink-0 items-center justify-center">
            <Check className="size-4 text-ink" aria-hidden />
          </span>
        </span>
      </div>
    )
  }

  const effortFixed = efforts.length < 2
  const catalogEmpty = searchRows.length === 0

  /** The Automatic row: selected while no model is stored. `inset` lines it up with the favorites' grip column. */
  const renderAutomatic = (inset: boolean) => {
    if (!automaticRow) return null
    const current = automaticSelected ?? value == null
    return (
      <div
        className={cn(
          'flex h-10 shrink-0 items-center rounded-md transition-colors duration-100',
          inset ? 'pr-2' : 'px-2',
          current
            ? activeKey === AUTOMATIC_ROW
              ? 'bg-surface-active'
              : 'bg-surface-selected'
            : activeKey === AUTOMATIC_ROW
              ? 'bg-surface-hover'
              : undefined,
        )}
      >
        {inset ? <span className="size-8 shrink-0" aria-hidden /> : null}
        <Pressable
          id={`model-option-${AUTOMATIC_ROW}`}
          data-model-option={AUTOMATIC_ROW}
          data-model-row={AUTOMATIC_ROW}
          disabled={disabled}
          aria-pressed={current}
          onClick={() => pickRow(automaticRows[0])}
          onMouseEnter={() => setActiveIndex(0)}
          className="flex h-10 min-w-0 flex-1 items-center gap-2.5 rounded-md text-left disabled:opacity-40"
        >
          <span className="truncate">{automaticRow.label}</span>
          <span className="ml-auto flex size-6 shrink-0 items-center justify-center">
            {current ? <Check className="size-4 text-ink" aria-hidden /> : null}
          </span>
        </Pressable>
      </div>
    )
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col font-inter text-sm text-ink">
      <div className="flex h-11 shrink-0 items-center gap-2 border-b border-edge px-3">
        <Search className="size-4 shrink-0 text-ink-faint" aria-hidden />
        <input
          type="search"
          value={filter}
          onChange={(event) => {
            setFilter(event.target.value)
            setActiveIndex(0)
          }}
          onKeyDown={onSearchKeyDown}
          // biome-ignore lint/a11y/noAutofocus: the menu opened to pick a model; typing is the fastest way to one
          autoFocus={autoFocusSearch}
          placeholder="Search models"
          aria-label="filter models"
          aria-activedescendant={
            activeKey ? `model-option-${activeKey}` : undefined
          }
          role="combobox"
          aria-expanded="true"
          aria-controls="model-picker-list"
          autoCapitalize="none"
          autoCorrect="off"
          autoComplete="off"
          spellCheck={false}
          className="h-9 min-w-0 flex-1 bg-transparent text-sm text-ink outline-none placeholder:text-ink-faint [&::-webkit-search-cancel-button]:hidden"
        />
      </div>

      <div
        id="model-picker-list"
        ref={listRef}
        data-model-menu-view={showCatalog ? 'catalog' : 'favorites'}
        // `relative`: the rows' screen-reader text is absolutely placed, and
        // would otherwise lie outside the list and let the picker itself scroll.
        className="relative flex min-h-0 flex-1 flex-col gap-0.5 overflow-y-auto overscroll-contain p-1.5"
      >
        {loading ? (
          <div className="px-2 py-3 text-ink-faint">Loading model catalog…</div>
        ) : showCatalog ? (
          catalogEmpty && !automaticRow ? (
            <div className="px-2 py-3 text-ink-faint">
              {searching
                ? `No model matches "${filter.trim()}".`
                : onAddProvider
                  ? 'No providers yet. Add one to get models.'
                  : 'No models are configured.'}
            </div>
          ) : (
            <>
              {renderAutomatic(false)}
              {renderSearch()}
            </>
          )
        ) : (
          <>
            {renderAutomatic(true)}
            {renderUnavailable()}
            {favoritesEmpty && !unavailableValue ? (
              <div className="px-2 py-3 text-ink-faint">
                {options.length === 0
                  ? 'No models yet. Add a provider to get some.'
                  : 'Star a model to keep it here.'}
              </div>
            ) : (
              <>
                {favoriteRows
                  .filter((row) => !row.pinned)
                  .map((row) => (
                    <div
                      key={row.id}
                      className={cn(
                        'group/model-row flex h-10 shrink-0 items-center rounded-md pr-2 transition-colors duration-100',
                        rowClass(`fav:${row.id}`, row.id),
                      )}
                    >
                      <span className="size-8 shrink-0" aria-hidden />
                      {renderSelect(`fav:${row.id}`, row.id, row.effort)}
                      {renderStar(`fav:${row.id}`, row.id)}
                    </div>
                  ))}
                <Reorder.Group
                  as="div"
                  axis="y"
                  className="flex flex-col gap-0.5"
                  values={favorites.shown.map((entry) => entry.id)}
                  onReorder={(ids: ModelId[]) =>
                    favorites.reorder(reorderPinned(favorites.shown, ids))
                  }
                >
                  {favoriteRows
                    .filter((row) => row.pinned)
                    .map((row) => {
                      const option = optionsById.get(row.id)
                      const label = option
                        ? formatModelLabel(option.label)
                        : row.id
                      const at = favorites.shown.findIndex(
                        (entry) => entry.id === row.id,
                      )
                      return (
                        <div
                          key={row.id}
                          className={cn(
                            'group/model-row h-10 shrink-0 rounded-md pr-2 transition-colors duration-100',
                            rowClass(`fav:${row.id}`, row.id),
                          )}
                        >
                          {disabled ? (
                            <div className="flex h-10 items-center">
                              <span className="size-8 shrink-0" aria-hidden />
                              {renderSelect(
                                `fav:${row.id}`,
                                row.id,
                                row.effort,
                              )}
                              {renderStar(`fav:${row.id}`, row.id)}
                            </div>
                          ) : (
                            <PinnedRow
                              id={row.id}
                              label={label}
                              reduceMotion={reduceMotion}
                              onStep={(direction) => {
                                const to =
                                  direction === 'up'
                                    ? at - 1
                                    : direction === 'down'
                                      ? at + 1
                                      : direction === 'first'
                                        ? 0
                                        : favorites.shown.length - 1
                                if (
                                  to === at ||
                                  to < 0 ||
                                  to >= favorites.shown.length
                                ) {
                                  return
                                }
                                favorites.reorder(
                                  movePinnedModel(favorites.shown, row.id, to),
                                )
                              }}
                            >
                              {renderSelect(
                                `fav:${row.id}`,
                                row.id,
                                row.effort,
                              )}
                              {renderStar(`fav:${row.id}`, row.id)}
                            </PinnedRow>
                          )}
                        </div>
                      )
                    })}
                </Reorder.Group>
              </>
            )}

            {/* All models: the whole catalog, grouped by provider, folded
 under the favorites; a model is a click away without leaving
 the menu. The wrapper is
                `display: contents` so the header is a direct child of the
 scrolling list and can stick to either edge: at the bottom
 while folded (visible even when the favorites overflow a
 short menu), at the top while the catalog scrolls under it. */}
            {showAllModels ? (
              <div
                data-all-models={allModelsOpen ? 'open' : 'closed'}
                className="contents"
              >
                <Pressable
                  ref={allModelsRef}
                  aria-expanded={allModelsOpen}
                  aria-controls="model-picker-all-models"
                  onClick={toggleAllModels}
                  className={cn(
                    'sticky -top-1.5 -bottom-1.5 z-10 flex h-9 w-full shrink-0 items-center gap-2 bg-popover px-2 text-xs font-medium text-ink-faint hover:text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50',
                    !favoritesEmpty && 'mt-1 border-t border-edge',
                  )}
                >
                  <ChevronRight
                    aria-hidden
                    className={cn(
                      'size-4 shrink-0 transition-transform duration-[var(--motion-duration-control)]',
                      allModelsOpen && 'rotate-90',
                    )}
                  />
                  <span className="min-w-0 flex-1 truncate text-left">
                    All models
                  </span>
                  <span className="shrink-0 tabular-nums">
                    {options.length}
                  </span>
                </Pressable>
                {allModelsOpen ? (
                  <section
                    id="model-picker-all-models"
                    aria-label="All models"
                    className="flex flex-col gap-0.5"
                  >
                    {renderGroups(allGroups, 'all:')}
                  </section>
                ) : null}
              </div>
            ) : null}
          </>
        )}
      </div>

      {showReasoningEffort ? (
        <div className="shrink-0 border-t border-edge px-3 py-2.5">
          {value && !effortFixed ? (
            <ReasoningEffortSlider
              options={efforts}
              value={thinkingLevel}
              onChange={onThinkingLevelChange}
              disabled={disabled || loading}
              layout="stacked"
            />
          ) : (
            <div className="flex min-h-6 items-baseline justify-between gap-3">
              <span className="font-medium text-ink">Reasoning effort</span>
              <span className="text-ink-faint">
                {value ? 'Fixed for this model' : 'Choose a model to adjust'}
              </span>
            </div>
          )}
          {value && onSpeedChange && speeds.length > 0 ? (
            <SpeedControl
              speeds={speeds}
              value={speed}
              onChange={onSpeedChange}
              disabled={disabled || loading}
              className="mt-2.5 border-t border-edge pt-2"
            />
          ) : null}
        </div>
      ) : null}

      <div className="flex h-11 shrink-0 items-center justify-between gap-1 border-t border-edge px-1.5">
        {onEdit ? (
          <Button
            type="button"
            variant="quiet"
            title="Every model by provider, and your favorites"
            disabled={disabled}
            onClick={onEdit}
          >
            <LayoutGrid className="size-4" aria-hidden />
            Manage models
          </Button>
        ) : (
          <span />
        )}
        {onAddProvider ? (
          <Button
            type="button"
            aria-label="Add a provider"
            variant="quiet"
            disabled={disabled}
            onClick={onAddProvider}
          >
            <Plus className="size-4" aria-hidden />
            Add provider
          </Button>
        ) : null}
      </div>
    </div>
  )
}
