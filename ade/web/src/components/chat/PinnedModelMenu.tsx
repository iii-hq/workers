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
  type CSSProperties,
  type KeyboardEvent,
  type PointerEvent,
  type ReactNode,
  useEffect,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import { Pressable } from '@/components/ui/Pressable'
import { useMediaQuery } from '@/hooks/use-media-query'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import type { ProviderListEntry } from '@/lib/models-catalog'
import { movePinnedModel, type PinnedModel } from '@/lib/pinned-models'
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
import { ModelIdentityMeta, modelIdentityTitle } from './ModelIdentity'
import { ModelMark } from './ModelMark'
import {
  ModelFacts,
  ModelFoot,
  ModelsLoading,
  NeedsNote,
  NoModelMatches,
  NoProviders,
  noModelsReason,
  ProviderHead,
} from './ModelRows'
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
import { XaiDiscoveryStatus } from './XaiDiscoveryStatus'

/** The chord the composer listens for; the footer spells it. */
export const CYCLE_EFFORT_BINDING = 'Mod+Shift+/'

const NAV_KEYS = ['ArrowDown', 'ArrowUp', 'Home', 'End', 'Enter', 'Escape']

interface PinnedModelMenuProps {
  value: ModelId | null
  options: ModelOption[]
  providers: ProviderListEntry[]
  pinned: PinnedModel[]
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
  onPinnedChange: (next: PinnedModel[]) => void
  /** The row that stores no model, ahead of the favorites and the search results. */
  automatic?: ModelPickerAutomatic
  /** Whether the Automatic row is the selection; defaults to `value == null`. A stored id the
   *  options do not list reaches the menu as a null `value` but is not automatic. */
  automaticSelected?: boolean
  /** Open a provider's configuration; absent hides the Configure links. */
  onConfigureProvider?: (providerId: string) => void
  /** Open the registry page; absent hides the footer's Add provider. */
  onAddProvider?: () => void
  /** Open the library dialog (Manage models): every model, the five
   *  favorite slots — where favorites are pinned, unpinned and arranged. */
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
 * The composer's model menu: a search, the favorites (up to five, drag the
 * grip to reorder, the current one checked, each with the effort it was
 * last used at), a collapsible All models section with the whole catalog
 * grouped under each provider's mark and name, the effort slider for the
 * current model, and a footer with Manage models (the library dialog,
 * where the five favorites are pinned and arranged) and Add provider (the
 * registry page). All models opens collapsed under the favorites and
 * expanded when there are none, so the menu stays short without hiding
 * the catalog. Typing searches the whole catalog: the list becomes every
 * matching model grouped by provider, with a Configure link per provider.
 */
/** A window too short for the list to keep rows of its own over the effort
 *  slider and the footer (a phone on its side): there the menu scrolls whole,
 *  under the search. */
const SHORT_WINDOW_QUERY = '(max-height: 480px)'

/** Five 38px rows and their padding: a search never opens a shorter list. */
const MIN_SEARCH_LIST_HEIGHT = 5 * 38 + 4 * 2 + 12

export function PinnedModelMenu({
  value,
  options,
  providers,
  pinned,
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
  // The list's height when a search began: results scroll inside it, so the
  // popover never jumps as the filter narrows or widens them.
  const [heldListHeight, setHeldListHeight] = useState<number | null>(null)
  const short = useMediaQuery(SHORT_WINDOW_QUERY)
  const menuRef = useRef<HTMLDivElement>(null)
  const searchRef = useRef<HTMLDivElement>(null)
  const listRef = useRef<HTMLDivElement>(null)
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
  // A typed filter is a question about every model, not about the five:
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
  // of the five (an agent profile picked it, say) it leads them, unstarred.
  const favoriteRows: Array<{
    id: ModelId
    effort: ThinkingLevel | undefined
    pinned: boolean
  }> = showCatalog
    ? []
    : [
        ...(value &&
        optionsById.has(value) &&
        !pinned.some((p) => p.id === value)
          ? [{ id: value, effort: undefined, pinned: false }]
          : []),
        ...pinned
          .filter((entry) => optionsById.has(entry.id))
          .map((entry) => ({
            id: entry.id,
            effort: entry.effort,
            pinned: true,
          })),
      ]
  const favoritesEmpty = favoriteRows.length === 0
  // Collapsed under the favorites; open from the start when there are none
  // to show, so the menu never opens on an empty list.
  const [allModelsOpen, setAllModelsOpen] = useState(favoritesEmpty)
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
    // reveals are in view rather than below the fold. Only the list moves:
    // `scrollIntoView` would push the search out of the menu too.
    if (next) {
      window.requestAnimationFrame(() => {
        const list = short ? menuRef.current : listRef.current
        const over = short ? (searchRef.current?.offsetHeight ?? 0) : 0
        const head = allModelsRef.current
        const section = head?.nextElementSibling
        if (!list || !head || !section) return
        list.scrollTo?.({
          top:
            list.scrollTop +
            section.getBoundingClientRect().top -
            head.offsetHeight -
            over -
            list.getBoundingClientRect().top,
          behavior: reduceMotion ? 'auto' : 'smooth',
        })
      })
    }
  }

  const pick = (id: ModelId, effort: ThinkingLevel | undefined) => {
    if (disabled || loading || !selectable(id)) return
    onSelect(id, effort)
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
   * the provider has several), then the effort (favorites) or the context
   * and the price (the catalog), and the check. GPT-5.5 through OpenAI (an
   * API key) and through Codex (the subscription) read as two. Under its
   * provider's own name (`grouped`) a row does not repeat it.
   */
  const renderSelect = (
    key: string,
    id: ModelId,
    place: 'favorite' | 'search' | 'grouped',
    rowEffort?: ThinkingLevel,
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
      place !== 'favorite' || effort === undefined || !showReasoningEffort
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
        className="flex h-9.5 min-w-0 flex-1 items-center gap-2.5 rounded-md text-left disabled:opacity-40"
      >
        <ModelMark
          modelId={id}
          modelLabel={option.label}
          providerIconSvg={provider?.icon_svg}
          providerLabel={label}
          providerId={providerForModel(id)}
        />
        <span className="min-w-0 truncate">
          {formatModelLabel(option.label)}
        </span>
        {place === 'grouped' ? null : (
          <ModelIdentityMeta
            providerId={providerId}
            providerLabel={label || null}
            provider={provider}
            account={account}
            accountStyle="dot"
            className="text-body"
          />
        )}
        <span className="ml-auto flex shrink-0 items-center gap-1 pl-1">
          {effortLabel ? (
            <span className="text-body text-ink-faint">{effortLabel}</span>
          ) : null}
          {place === 'favorite' ? null : (
            <ModelFacts
              option={option}
              providerId={providerId}
              provider={provider}
              account={account}
            />
          )}
          <span className="flex size-6 items-center justify-center">
            {current ? <Check className="size-4 text-ink" aria-hidden /> : null}
          </span>
        </span>
      </Pressable>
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
          <ProviderHead
            providerId={group.label}
            providerLabel={state.providerLabel}
            provider={provider}
            account={accountOf(accounts, group.label)}
            onConfigure={
              (state.configured || state.catalogIsUsable) && onConfigureProvider
                ? () => onConfigureProvider(group.label)
                : undefined
            }
          />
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
              className="flex h-9.5 w-full min-w-0 items-center gap-3 rounded-md px-2 text-left text-ink hover:bg-surface-hover focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-40"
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
                  'flex h-9.5 shrink-0 items-center rounded-md px-2 transition-colors duration-100',
                  rowClass(`${prefix}${option.id}`, option.id),
                )}
              >
                {renderSelect(`${prefix}${option.id}`, option.id, 'grouped')}
              </div>
            ))
          ) : group.label === 'xai' && provider?.discovery ? null : (
            <div className="px-2 py-2 text-ink-faint">
              {noModelsReason(group.label, provider, state)}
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
              'flex h-9.5 shrink-0 items-center rounded-md px-2 transition-colors duration-100',
              rowClass(row.option.id, row.option.id),
            )}
          >
            {renderSelect(row.option.id, row.option.id, 'search')}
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
          className="flex h-9.5 w-full min-w-0 shrink-0 items-center gap-2.5 rounded-md px-2 text-left text-ink hover:bg-surface-hover focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-40"
        >
          <ProviderIcon
            iconSvg={provider?.icon_svg}
            label={label}
            providerId={row.providerId}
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
        className="flex h-9.5 shrink-0 items-center rounded-md bg-surface-selected pr-2"
      >
        <span className="size-8 shrink-0" aria-hidden />
        <span className="flex min-w-0 flex-1 items-center gap-2.5">
          <ModelMark
            modelId={unavailableValue}
            modelLabel={name}
            providerIconSvg={provider?.icon_svg}
            providerLabel={label}
            providerId={providerId}
          />
          <span className="min-w-0 truncate">{name}</span>
          <ModelIdentityMeta
            providerId={providerId}
            providerLabel={label || null}
            provider={provider}
            account={accountOf(accounts, providerId)}
            accountStyle="dot"
            className="text-body"
          />
          <NeedsNote className="ml-auto text-body">Unavailable</NeedsNote>
          <span className="flex size-6 shrink-0 items-center justify-center">
            <Check className="size-4 text-ink" aria-hidden />
          </span>
        </span>
      </div>
    )
  }

  const catalogEmpty = searchRows.length === 0

  /** The Automatic row: selected while no model is stored. `inset` lines it up with the favorites' grip column. */
  const renderAutomatic = (inset: boolean) => {
    if (!automaticRow) return null
    const current = automaticSelected ?? value == null
    return (
      <div
        className={cn(
          'flex h-9.5 shrink-0 items-center rounded-md transition-colors duration-100',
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
          className="flex h-9.5 min-w-0 flex-1 items-center gap-2.5 rounded-md text-left disabled:opacity-40"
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
    <div
      ref={menuRef}
      className={cn(
        'flex min-h-0 flex-1 flex-col font-inter text-sm text-ink',
        short && 'scroll-pt-11 overflow-y-auto overscroll-contain',
      )}
    >
      <div
        ref={searchRef}
        className={cn(
          'flex h-11 shrink-0 items-center gap-2 border-b border-edge px-3',
          short && 'sticky top-0 z-20 bg-popover',
        )}
      >
        <Search className="size-4 shrink-0 text-ink-faint" aria-hidden />
        <input
          type="search"
          value={filter}
          onChange={(event) => {
            const next = event.target.value
            if (!searching && filterWordsOf(next).length > 0) {
              setHeldListHeight(
                Math.max(
                  listRef.current?.offsetHeight ?? 0,
                  MIN_SEARCH_LIST_HEIGHT,
                ),
              )
            }
            setFilter(next)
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
        className={cn(
          'flex flex-col gap-0.5 p-1.5',
          short
            ? 'shrink-0'
            : 'min-h-0 flex-1 overflow-y-auto overscroll-contain',
          searching &&
            !short &&
            heldListHeight != null &&
            'flex-[0_1_auto] h-(--held-list-height)',
        )}
        style={
          searching && heldListHeight != null
            ? ({ '--held-list-height': `${heldListHeight}px` } as CSSProperties)
            : undefined
        }
      >
        {loading ? (
          <ModelsLoading />
        ) : showCatalog ? (
          catalogEmpty && !automaticRow ? (
            <NoModelMatches query={filter.trim()} />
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
              options.length === 0 && allGroups.length === 0 ? (
                <NoProviders
                  size="menu"
                  onAddProvider={onAddProvider}
                  disabled={disabled}
                />
              ) : (
                <p className="px-2 py-3 text-body text-ink-faint">
                  {options.length === 0
                    ? 'No models yet. Configure a provider to get some.'
                    : onEdit
                      ? 'No favorites yet. Pin up to five in Manage models.'
                      : 'No favorites yet.'}
                </p>
              )
            ) : (
              <>
                {favoriteRows
                  .filter((row) => !row.pinned)
                  .map((row) => (
                    <div
                      key={row.id}
                      className={cn(
                        'flex h-9.5 shrink-0 items-center rounded-md pr-2 transition-colors duration-100',
                        rowClass(`fav:${row.id}`, row.id),
                      )}
                    >
                      <span className="size-8 shrink-0" aria-hidden />
                      {renderSelect(
                        `fav:${row.id}`,
                        row.id,
                        'favorite',
                        row.effort,
                      )}
                    </div>
                  ))}
                <Reorder.Group
                  as="div"
                  axis="y"
                  className="flex flex-col gap-0.5"
                  values={pinned.map((entry) => entry.id)}
                  onReorder={(ids: ModelId[]) =>
                    onPinnedChange(reorderPinned(pinned, ids))
                  }
                >
                  {favoriteRows
                    .filter((row) => row.pinned)
                    .map((row) => {
                      const option = optionsById.get(row.id)
                      const label = option
                        ? formatModelLabel(option.label)
                        : row.id
                      const at = pinned.findIndex(
                        (entry) => entry.id === row.id,
                      )
                      return (
                        <div
                          key={row.id}
                          className={cn(
                            'h-9.5 shrink-0 rounded-md pr-2 transition-colors duration-100',
                            rowClass(`fav:${row.id}`, row.id),
                          )}
                        >
                          {disabled ? (
                            <div className="flex h-9.5 items-center">
                              <span className="size-8 shrink-0" aria-hidden />
                              {renderSelect(
                                `fav:${row.id}`,
                                row.id,
                                'favorite',
                                row.effort,
                              )}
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
                                        : pinned.length - 1
                                if (
                                  to === at ||
                                  to < 0 ||
                                  to >= pinned.length
                                ) {
                                  return
                                }
                                onPinnedChange(
                                  movePinnedModel(pinned, row.id, to),
                                )
                              }}
                            >
                              {renderSelect(
                                `fav:${row.id}`,
                                row.id,
                                'favorite',
                                row.effort,
                              )}
                            </PinnedRow>
                          )}
                        </div>
                      )
                    })}
                </Reorder.Group>
              </>
            )}

            {/* All models: the whole catalog, grouped by provider, folded
 under the favorites so the menu stays short; a model is a
 click away without leaving the menu. The wrapper is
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
                    'sticky -top-1.75 -bottom-1.5 z-10 flex h-9.5 w-full shrink-0 items-center gap-2 bg-popover px-2 text-sm text-ink-faint hover:text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50',
                    short && 'static',
                    !favoritesEmpty && 'mt-1 border-t border-edge',
                  )}
                >
                  <ChevronRight
                    aria-hidden
                    className={cn(
                      'size-4 shrink-0 transition-transform duration-(--motion-duration-control)',
                      allModelsOpen && 'rotate-90',
                    )}
                  />
                  <span className="min-w-0 flex-1 truncate text-left">
                    All models
                  </span>
                  <span className="shrink-0 text-body tabular-nums">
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
        <ModelFoot
          hasModel={Boolean(value)}
          efforts={efforts}
          thinkingLevel={thinkingLevel}
          onThinkingLevelChange={onThinkingLevelChange}
          speeds={speeds}
          speed={speed}
          onSpeedChange={onSpeedChange}
          disabled={disabled || loading}
          className="px-3.5 py-3"
        />
      ) : null}

      <div className="flex h-11 shrink-0 items-center justify-between gap-1 border-t border-edge px-1.5">
        {onEdit ? (
          <Button
            type="button"
            variant="ghost"
            title="Pin up to five favorites and arrange them"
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
            variant="ghost"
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
