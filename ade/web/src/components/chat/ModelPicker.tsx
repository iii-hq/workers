import {
  ArrowLeft,
  Check,
  ChevronDown,
  ChevronRight,
  Info,
  Plus,
  RefreshCw,
  Zap,
} from '@iii-workers/icons'
import {
  type KeyboardEvent,
  type RefObject,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import {
  useFavoriteModels,
  useHeldFavorites,
} from '@/hooks/use-favorite-models'
import { useMediaQuery } from '@/hooks/use-media-query'
import { useModelAccounts } from '@/hooks/use-provider-accounts-value'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import { bindingMatchesEvent } from '@/lib/keybindings/bindings'
import {
  discoveryBlocksModels,
  type ProviderListEntry,
} from '@/lib/models-catalog'
import { NEUTRAL_SURFACE } from '@/lib/neutral-surface'
import { isPinned } from '@/lib/pinned-models'
import { accountOf, ProviderAccountsProvider } from '@/lib/provider-accounts'
import { connectionKindOf } from '@/lib/provider-connection'
import { playUiSound } from '@/lib/ui-sounds'
import { cn } from '@/lib/utils'
import { useUnsavedGuard } from '@/pages/Configuration/tabs/WorkersTab/useUnsavedGuard'
import {
  type ModelId,
  type ModelOption,
  type ReasoningEffortOption,
  type SpeedLevel,
  THINKING_LEVELS,
  THINKING_OFF,
  type ThinkingLevel,
} from '@/types/chat'
import { AccountDot } from './AccountCard'
import { AddProviderPanel } from './AddProviderPanel'
import { FavoriteStar } from './FavoriteStar'
import { ModelDetailsPopover } from './ModelDetailsPopover'
import {
  ConnectionIcon,
  ModelIdentityMeta,
  modelIdentityTitle,
} from './ModelIdentity'
import { ModelLibraryDialog } from './ModelLibraryDialog'
import { ModelMark } from './ModelMark'
import {
  AUTOMATIC_ROW,
  automaticMatches,
  buildProviderGroups,
  filterWordsOf,
  flattenSearchGroups,
  type ModelPickerAutomatic,
  modellessCandidates,
  providerDisplayName,
  providerGroupState,
  useModellessProviders,
} from './model-picker-catalog'
import {
  formatEffortLabel,
  formatModelLabel,
  formatProviderLabel,
  modelNameFromId,
  providerForModel,
  providerPresentationFor,
} from './model-picker-presentation'
import { PinnedModelMenu } from './PinnedModelMenu'
import { ProviderConfigurationPanel } from './ProviderConfigurationPanel'
import { ProviderIcon } from './ProviderIcon'
import { ReasoningEffortSlider } from './ReasoningEffortSlider'
import {
  effectiveSpeed,
  SpeedControl,
  speedLabel,
  speedOptionsFor,
  TOGGLE_FAST_BINDING,
  toggledSpeed,
} from './SpeedControl'
import { XaiDiscoveryStatus } from './XaiDiscoveryStatus'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

const DEFAULT_EFFORT: ReasoningEffortOption = {
  effort: 'default',
  description: 'use the model default',
}

const FILTER_KEYS = ['ArrowDown', 'ArrowUp', 'Home', 'End', 'Enter', 'Escape']
const MODEL_PICKER_PAGE_TRANSITION_MS = 250

export interface ModelPickerProps {
  value: ModelId | null
  options: ModelOption[]
  /** The harness `options` belong to; a favorite is starred in one. */
  harness?: string
  /** Incremented by a parent CTA to open this picker when its trigger is visible. */
  openRequest?: number
  thinkingLevel: ThinkingLevel
  onChange: (next: ModelId, thinkingLevel?: ThinkingLevel) => unknown
  onThinkingLevelChange: (next: ThinkingLevel) => void
  /** The chat's chosen speed; shown only for models that advertise a tier. */
  speed?: SpeedLevel
  /** Absent hides the Speed switch (pickers that configure no sends). */
  onSpeedChange?: (next: SpeedLevel) => void
  disabled?: boolean
  loading?: boolean
  showRefresh?: boolean
  /** Copy shown when models exist but this optional field has no selection. */
  placeholder?: string
  /** Worker/profile pickers can hide provider setup owned by chat settings. */
  showProviderConfiguration?: boolean
  /** Worker/profile pickers can choose a model without configuring effort. */
  showReasoningEffort?: boolean
  /** Providers declared to the router; defaults to the chat context's list. */
  providers?: ProviderListEntry[]
  /**
   * A choice that stores no model (a worker resolves one itself). It leads
   * the list, is selected while `value` is null, and its label is the
   * trigger whenever `value` is null, loading and empty catalogs included.
   */
  automatic?: ModelPickerAutomatic
  className?: string
  /** Styling hook for compact placements such as the chat composer. */
  triggerClassName?: string
  /**
   * `subtle` renders the trigger as quiet text with a disclosure chevron that
   * only gains a background on hover — the chat composer's model label.
   */
  triggerAppearance?: 'default' | 'subtle'
}

interface PickerSubpageHeaderProps {
  title: string
  description: string
  onBack?: () => void
  backButtonRef?: RefObject<HTMLButtonElement | null>
  /** Held while the page waits on something (an add opening its settings). */
  backDisabled?: boolean
}

function PickerSubpageHeader({
  title,
  description,
  onBack,
  backButtonRef,
  backDisabled,
}: PickerSubpageHeaderProps) {
  return (
    <div className="flex shrink-0 items-start gap-2 px-4 py-3 pr-12">
      {onBack ? (
        <IconButton
          ref={backButtonRef}
          label="back to models"
          tooltip="Back to models"
          disabled={backDisabled}
          onClick={onBack}
          className="relative"
        >
          <span
            className="pointer-events-none absolute top-1/2 left-1/2 size-[max(100%,3rem)] -translate-1/2 pointer-fine:hidden"
            aria-hidden="true"
          />
          <ArrowLeft className="size-4 shrink-0" aria-hidden />
        </IconButton>
      ) : null}
      <div className={cn('min-w-0 flex-1', onBack && 'pt-0.5')}>
        <h2 className="font-inter text-lg font-semibold text-ink">{title}</h2>
        <p className="font-inter text-sm text-pretty text-ink-faint">
          {description}
        </p>
      </div>
    </div>
  )
}

/**
 * Room the desktop picker needs above its trigger: the search, a few rows,
 * the effort slider and the footer. With less above and more below, it
 * opens below instead.
 */
const MENU_MIN_ROOM_ABOVE = 360

export function pickMenuSide(trigger: HTMLElement | null): 'top' | 'bottom' {
  if (!trigger) return 'top'
  const rect = trigger.getBoundingClientRect()
  const below = window.innerHeight - rect.bottom
  return rect.top >= MENU_MIN_ROOM_ABOVE || rect.top >= below ? 'top' : 'bottom'
}

/**
 * The trigger as the open menu's anchor, without its label's changes. The
 * label grows and shrinks with the effort and the speed picked in the menu,
 * and a menu lined up with the trigger's right edge slid along where the left
 * one is held. So the picker measures the trigger right before it changes the
 * label and right after, and only that difference is taken out: the menu
 * still follows a trigger that the layout moves or resizes.
 */
export function steadyAnchor(trigger: RefObject<HTMLElement | null>) {
  let before: { element: HTMLElement; rect: DOMRect } | null = null
  let shifted: { element: HTMLElement; by: number } | null = null
  return {
    get contextElement() {
      return trigger.current ?? undefined
    },
    getBoundingClientRect: () => {
      const element = trigger.current
      if (!element) return new DOMRect()
      const rect = element.getBoundingClientRect()
      // The phone sheet and the desktop menu each have their own trigger.
      const by = shifted?.element === element ? shifted.by : 0
      return new DOMRect(rect.x + by, rect.y, rect.width, rect.height)
    },
    /** Call before a change that reaches the label. */
    labelWillChange: () => {
      const element = trigger.current
      before = element && { element, rect: element.getBoundingClientRect() }
    },
    /** Call once the new label is laid out. */
    labelChanged: () => {
      if (!before || before.element !== trigger.current) return
      const { element, rect: old } = before
      before = null
      const rect = element.getBoundingClientRect()
      // Right edge held, as in the composer: there is nothing to take out.
      if (Math.abs(rect.left - old.left) > Math.abs(rect.right - old.right)) {
        return
      }
      const was = shifted?.element === element ? shifted.by : 0
      shifted = { element, by: was - (rect.right - old.right) }
    },
  }
}

function stopMenuTabPropagation(event: KeyboardEvent<HTMLElement>) {
  if (event.key === 'Tab') event.stopPropagation()
}

/**
 * The dropdown's typeahead claims every printable key that reaches its
 * popup (Base UI calls preventDefault to jump to a matching item) and its
 * list navigation claims the arrows, so a text field inside the picker (the
 * model search, a provider's settings) could not be typed in. Keys pressed
 * in a field stop at the pages; Escape still reaches the menu to close it.
 */
function keepKeysInTextFields(event: KeyboardEvent<HTMLElement>) {
  if (event.key === 'Escape') return
  const target = event.target
  if (
    target instanceof HTMLElement &&
    (target.isContentEditable || target.matches('input, textarea, select'))
  ) {
    event.stopPropagation()
  }
}

/**
 * The Off entry sits right after Default. `supportsThinkingOff` true offers
 * it, `false` hides it (the model always reasons or the provider has no
 * switch), unknown shows it disabled so the gap is visible, not silent.
 */
function offOptionFor(model: ModelOption): ReasoningEffortOption[] {
  if (model.supportsThinkingOff === false) return []
  return [
    {
      effort: THINKING_OFF,
      description:
        model.supportsThinkingOff === true
          ? 'no reasoning'
          : 'not confirmed for this model',
      disabled: model.supportsThinkingOff !== true,
    },
  ]
}

export function effortOptionsFor(
  model: ModelOption | undefined,
): ReasoningEffortOption[] {
  if (!model) return []
  if (model.reasoningEfforts && model.reasoningEfforts.length > 0) {
    return [
      DEFAULT_EFFORT,
      ...offOptionFor(model),
      ...inEffortOrder(
        model.reasoningEfforts.filter(
          (option) =>
            option.effort !== 'default' && option.effort !== THINKING_OFF,
        ),
      ),
    ]
  }
  if (!model.supportsThinking) return []
  return [
    DEFAULT_EFFORT,
    ...offOptionFor(model),
    ...THINKING_LEVELS.filter((effort) => effort !== 'default').map(
      (effort) => ({ effort }),
    ),
  ]
}

/** Effort levels from least to most, whatever order a provider lists them in. */
const EFFORT_RANK: readonly string[] = [
  'none',
  'minimal',
  'low',
  'medium',
  'high',
  'xhigh',
  'max',
]

/**
 * A scale reads left to right, least to most. Providers list their levels in
 * their own order (OpenRouter sends `max, high, low`), so the slider sorts
 * them; a level it does not know keeps its place after the known ones.
 */
export function inEffortOrder(
  options: readonly ReasoningEffortOption[],
): ReasoningEffortOption[] {
  const rank = (effort: string) => {
    const at = EFFORT_RANK.indexOf(effort)
    return at < 0 ? EFFORT_RANK.length : at
  }
  return options
    .map((option, index) => ({ option, index }))
    .sort(
      (a, b) =>
        rank(a.option.effort) - rank(b.option.effort) || a.index - b.index,
    )
    .map(({ option }) => option)
}

function effortSupported(
  options: ReasoningEffortOption[],
  effort: ThinkingLevel,
): boolean {
  return options.some((option) => option.effort === effort && !option.disabled)
}

/**
 * Hand a pick to the host and apply its effort once the host accepts it:
 * a synchronous host takes both at once, a promise-returning one (a model
 * switch mid-conversation) gets the effort only on `true`.
 */
function commitModelSelection(args: {
  next: ModelId
  effort: ThinkingLevel
  thinkingLevel: ThinkingLevel
  onChange: (next: ModelId, thinkingLevel?: ThinkingLevel) => unknown
  onThinkingLevelChange: (next: ThinkingLevel) => void
}): void {
  const { next, effort, thinkingLevel, onChange, onThinkingLevelChange } = args
  playUiSound('switch')
  const result = onChange(next, effort)
  const applyEffort = () => {
    if (effort !== thinkingLevel) onThinkingLevelChange(effort)
  }
  if (result instanceof Promise) {
    void result.then(
      (accepted) => {
        if (accepted === true) applyEffort()
      },
      () => undefined,
    )
  } else {
    applyEffort()
  }
}

/** The row key of a model among the favorites; its catalog row's is the id. */
const favoriteKey = (id: ModelId) => `fav:${id}`

type PickerPage = 'models' | 'provider' | 'add-provider'

export function ModelPicker({
  value,
  options,
  harness = DEFAULT_HARNESS_ID,
  openRequest,
  thinkingLevel,
  onChange,
  onThinkingLevelChange,
  speed,
  onSpeedChange,
  disabled,
  loading,
  showRefresh = true,
  placeholder = 'Choose model',
  showProviderConfiguration = true,
  showReasoningEffort = true,
  providers,
  automatic,
  className,
  triggerClassName,
  triggerAppearance = 'default',
}: ModelPickerProps) {
  const ctx = useConversationsCtxOptional()
  const presentProviders = providers ?? ctx?.presentProviders ?? []
  const mobileSheet = useMediaQuery('(max-width: 767px)')
  const [open, setOpen] = useState(false)
  const triggerRef = useRef<HTMLButtonElement>(null)
  const consumedOpenRequestRef = useRef(openRequest)
  const [configurationProvider, setConfigurationProvider] = useState<
    string | null
  >(null)
  const [renderedConfigurationProvider, setRenderedConfigurationProvider] =
    useState<string | null>(null)
  const [addProviderOpen, setAddProviderOpen] = useState(false)
  // The library dialog behind Manage models: every model, the favorites.
  const [libraryOpen, setLibraryOpen] = useState(false)
  const [menuSide, setMenuSide] = useState<'top' | 'bottom'>('top')
  // Each opening starts afresh, also one that catches the menu still closing.
  const [visit, setVisit] = useState(0)
  const [menuAnchor, setMenuAnchor] = useState(() => steadyAnchor(triggerRef))
  // An add on the Add a provider page waiting to open the new provider's
  // settings holds the page's back button meanwhile.
  const [addProviderBusy, setAddProviderBusy] = useState(false)
  const configurationGuard = useUnsavedGuard()
  // The favorites, each with the effort it was last used at.
  const favorites = useFavoriteModels(harness, options)
  const effortByModel = useRef(new Map<ModelId, ThinkingLevel>())
  const providerBackRef = useRef<HTMLButtonElement | null>(null)
  const addProviderBackRef = useRef<HTMLButtonElement | null>(null)
  const configurationOriginRef = useRef<HTMLElement | null>(null)
  const addProviderOriginRef = useRef<HTMLElement | null>(null)
  const returnFocusRef = useRef<HTMLElement | null>(null)

  const optionsById = useMemo(
    () => new Map(options.map((option) => [option.id, option])),
    [options],
  )

  const safeValue =
    value != null && options.some((option) => option.id === value)
      ? value
      : undefined
  const selected = safeValue ? optionsById.get(safeValue) : undefined
  // The chat's model while its provider is missing from the catalog (a
  // restart, a dropped connection): the trigger keeps naming it, marked
  // unavailable. Nothing here moves the chat to another model.
  const unavailableValue =
    !loading && value != null && !safeValue ? value : null
  const accounts = useModelAccounts(presentProviders)
  const selectedEfforts = useMemo(() => effortOptionsFor(selected), [selected])
  const selectedSpeeds = speedOptionsFor(selected)
  const shownSpeed = effectiveSpeed(selected, speed)
  const fastLabel = onSpeedChange ? speedLabel(shownSpeed) : ''
  const handleSpeedChange = onSpeedChange
    ? (next: SpeedLevel) => {
        playUiSound('tick')
        menuAnchor.labelWillChange()
        onSpeedChange(next)
      }
    : undefined
  const pickerDisabled = disabled || loading
  const subtle = triggerAppearance === 'subtle'
  const showEffort = selectedEfforts.length > 1 && thinkingLevel !== 'default'
  const effortLabel = formatEffortLabel(thinkingLevel)
  // Who serves it: the worker's own name and mark, so an Anthropic API key
  // and a Claude Code subscription read differently on the same model.
  const shownId = safeValue ?? unavailableValue ?? undefined
  const provider = providerPresentationFor(shownId, presentProviders)
  const providerEntry = presentProviders.find((p) => p.id === provider.id)
  const account = accountOf(accounts, provider.id)
  const connectionKind = connectionKindOf(provider.id, providerEntry, account)
  const automaticShown = automatic !== undefined && value == null
  const shownName = selected
    ? formatModelLabel(selected.label)
    : unavailableValue
      ? modelNameFromId(unavailableValue)
      : null
  const identityTitle = shownName
    ? modelIdentityTitle({
        modelLabel: shownName,
        providerLabel: provider.label,
        kind: connectionKind,
        account,
      }) + (unavailableValue ? ' · Unavailable' : '')
    : null
  const triggerLabel = shownName
    ? shownName
    : automaticShown
      ? automatic.label
      : loading
        ? 'Loading…'
        : options.length > 0
          ? placeholder
          : 'No models'

  // Both ways in place the menu: the trigger, and a request from elsewhere.
  const openMenu = useCallback(() => {
    setMenuSide(pickMenuSide(triggerRef.current))
    setMenuAnchor(steadyAnchor(triggerRef))
    setVisit((count) => count + 1)
    setOpen(true)
  }, [])

  useEffect(() => {
    if (
      openRequest === undefined ||
      consumedOpenRequestRef.current === openRequest
    ) {
      return
    }
    consumedOpenRequestRef.current = openRequest
    if (pickerDisabled || triggerRef.current?.getClientRects().length === 0) {
      return
    }
    setConfigurationProvider(null)
    setAddProviderOpen(false)
    openMenu()
  }, [openRequest, pickerDisabled, openMenu])

  // biome-ignore lint/correctness/useExhaustiveDependencies: the effort and the speed are the trigger: they are what the label shows
  useLayoutEffect(() => {
    menuAnchor.labelChanged()
  }, [menuAnchor, thinkingLevel, shownSpeed])

  useEffect(() => {
    if (pickerDisabled && open) setOpen(false)
  }, [pickerDisabled, open])

  useEffect(() => {
    if (configurationProvider !== null) return
    if (renderedConfigurationProvider === null) return
    const timeout = window.setTimeout(
      () => setRenderedConfigurationProvider(null),
      MODEL_PICKER_PAGE_TRANSITION_MS,
    )
    return () => window.clearTimeout(timeout)
  }, [configurationProvider, renderedConfigurationProvider])

  const activePage: PickerPage = configurationProvider
    ? 'provider'
    : addProviderOpen
      ? 'add-provider'
      : 'models'

  useEffect(() => {
    if (activePage === 'provider') {
      const focusBackButton = () => {
        providerBackRef.current?.focus()
      }
      providerBackRef.current?.focus()
      const frame = window.requestAnimationFrame(focusBackButton)
      return () => window.cancelAnimationFrame(frame)
    }
    if (activePage === 'add-provider') {
      const focusBackButton = () => {
        addProviderBackRef.current?.focus()
      }
      addProviderBackRef.current?.focus()
      const frame = window.requestAnimationFrame(focusBackButton)
      return () => window.cancelAnimationFrame(frame)
    }
    const returnFocus = returnFocusRef.current
    if (activePage === 'models' && returnFocus) {
      returnFocusRef.current = null
      returnFocus.focus()
    }
  }, [activePage])

  function rememberActiveElement(): HTMLElement | null {
    return document.activeElement instanceof HTMLElement
      ? document.activeElement
      : null
  }

  function openAddProvider() {
    addProviderOriginRef.current = rememberActiveElement()
    setAddProviderOpen(true)
  }

  function closeAddProvider() {
    returnFocusRef.current = addProviderOriginRef.current
    setAddProviderOpen(false)
  }

  function handleOpenChange(nextOpen: boolean) {
    if (nextOpen) {
      playUiSound('tick')
      openMenu()
      return
    }
    configurationGuard.tryNavigate(() => {
      setOpen(false)
      setConfigurationProvider(null)
      setAddProviderOpen(false)
    })
  }

  function openProviderConfiguration(providerId: string) {
    configurationOriginRef.current = rememberActiveElement()
    setAddProviderOpen(false)
    setRenderedConfigurationProvider(providerId)
    setConfigurationProvider(providerId)
  }

  const sheetHeading =
    activePage === 'models'
      ? 'Model'
      : activePage === 'add-provider'
        ? 'Add a provider'
        : renderedConfigurationProvider
          ? (formatProviderLabel(renderedConfigurationProvider) ??
            renderedConfigurationProvider)
          : 'Provider configuration'

  // The composer's model chip: an info button right beside the model (with
  // the account's dot when the provider has several); a click opens the
  // details (provider, login method, account, status).
  const detailsButton =
    subtle && shownName && provider.id ? (
      <ModelDetailsPopover
        modelId={shownId ?? null}
        modelLabel={shownName}
        providerId={provider.id}
        providerLabel={provider.label}
        provider={providerEntry}
        account={account}
        unavailable={Boolean(unavailableValue)}
        size={account?.multiple && account.color ? 'xs' : 'icon-xs'}
        // Its own hover chip, a hair apart from the model's.
        className="ml-0.5"
      >
        {/* Iconly's Info Circle stands its dot at the foot (a "!"):
            turned over it reads as the "i" of details. */}
        <Info className="size-4 rotate-180" aria-hidden />
        {account?.multiple && account.color ? (
          <AccountDot color={account.color} />
        ) : null}
      </ModelDetailsPopover>
    ) : null

  const pickerTrigger = (
    <Pressable
      ref={triggerRef}
      aria-label={
        loading
          ? 'model (loading catalog)'
          : selected
            ? `model: ${identityTitle}, reasoning effort: ${thinkingLevel}${fastLabel ? `, speed: ${shownSpeed}` : ''}`
            : unavailableValue
              ? `model: ${identityTitle}`
              : automaticShown
                ? `model: ${automatic.label}`
                : 'model'
      }
      aria-busy={loading || undefined}
      aria-haspopup={mobileSheet ? 'dialog' : 'menu'}
      aria-expanded={open}
      data-state={open ? 'open' : 'closed'}
      disabled={pickerDisabled}
      onClick={mobileSheet ? () => handleOpenChange(!open) : undefined}
      title={identityTitle ?? (automaticShown ? automatic.label : undefined)}
      className={cn(
        subtle
          ? // Quiet text that reads as part of the composer surface; the
            // hover/open chip is background only, with a disclosure chevron.
            'flex h-10 min-w-0 items-center gap-x-1.5 rounded-md pr-1.5 pl-2 font-inter text-sm text-ink hover:bg-surface-hover focus:outline-none focus-visible:ring-3 focus-visible:ring-ring/50 data-[state=open]:bg-surface-selected sm:h-8'
          : 'flex h-12 min-w-0 flex-1 items-center justify-between gap-x-2 rounded-md px-3 font-inter text-base text-ink hover:bg-surface-hover focus:outline-none focus-visible:ring-3 focus-visible:ring-ring/50 data-[state=open]:bg-surface-selected sm:h-9 sm:text-sm',
        pickerDisabled && 'pointer-events-none opacity-40',
        triggerClassName,
      )}
    >
      {shownName ? (
        <ModelMark
          modelId={shownId}
          modelLabel={shownName}
          providerIconSvg={provider.iconSvg}
          providerLabel={provider.label ?? provider.id ?? '?'}
          providerId={provider.id}
          className="text-ink-faint"
        />
      ) : null}
      <span className="flex min-w-0 flex-1 items-baseline gap-x-1.5 overflow-hidden whitespace-nowrap text-left">
        <span
          className={cn(
            'min-w-0 truncate',
            !shownName && !automaticShown && 'text-ink-faint',
            shownName && subtle && 'font-medium',
          )}
        >
          {triggerLabel}
        </span>
        {/* How the model is paid for (a key, a plan, this machine) and,
            when the provider has several accounts, which one: glyphs, so
            the composer row stays one line; the words are in the title. */}
        {shownName && provider.id && !subtle ? (
          <span
            data-model-connection
            className="flex shrink-0 items-center gap-1 self-center"
          >
            <ConnectionIcon kind={connectionKind} />
            {account?.multiple && account.color ? (
              <AccountDot color={account.color} />
            ) : null}
          </span>
        ) : null}
        {unavailableValue ? (
          <span data-model-unavailable className="shrink-0 text-warn">
            Unavailable
          </span>
        ) : null}
        {selected && showEffort ? (
          <span className="composer-model-effort min-w-0 truncate text-ink-faint">
            {effortLabel}
          </span>
        ) : null}
        {selected && fastLabel ? (
          <span
            data-speed-label
            className="flex shrink-0 items-center gap-0.5 self-center text-ink-faint"
          >
            <Zap className="size-4" aria-hidden />
            {fastLabel}
          </span>
        ) : null}
      </span>
      <ChevronDown
        aria-hidden
        className={cn(
          'size-4 shrink-0 text-ink-faint transition-transform duration-[var(--motion-duration-control)]',
          open && 'rotate-180',
        )}
      />
    </Pressable>
  )

  // The models page: the sheet lists the whole catalog on one page; the
  // desktop menu is the favorites, with the catalog folded under All models.
  const modelsPage = mobileSheet ? (
    <ModelPickerPanel
      key={visit}
      value={value}
      unavailableValue={unavailableValue}
      options={options}
      harness={harness}
      thinkingLevel={thinkingLevel}
      onChange={(next, effort) => {
        playUiSound('switch')
        const result = onChange(next, effort)
        if (result instanceof Promise) setOpen(false)
        return result
      }}
      onThinkingLevelChange={onThinkingLevelChange}
      speed={speed}
      onSpeedChange={handleSpeedChange}
      onConfigureProvider={
        showProviderConfiguration ? openProviderConfiguration : undefined
      }
      onAddProvider={showProviderConfiguration ? openAddProvider : undefined}
      showReasoningEffort={showReasoningEffort}
      automatic={
        automatic && {
          label: automatic.label,
          onSelect: () => {
            playUiSound('switch')
            automatic.onSelect()
            // No effort to adjust after this choice, so the sheet is done.
            setOpen(false)
          },
        }
      }
      disabled={disabled}
      loading={loading}
      autoFocusFilter={false}
    />
  ) : (
    <PinnedModelMenu
      key={visit}
      value={safeValue ?? null}
      unavailableValue={unavailableValue}
      automaticSelected={value == null}
      options={options}
      providers={presentProviders}
      pinned={favorites.pinned}
      listed={favorites.listed}
      thinkingLevel={thinkingLevel}
      efforts={selectedEfforts}
      speeds={selectedSpeeds}
      speed={shownSpeed}
      onSpeedChange={handleSpeedChange}
      disabled={disabled}
      loading={loading}
      onSelect={(next, pinEffort) => {
        const nextEfforts = effortOptionsFor(optionsById.get(next))
        const wanted = pinEffort ?? effortByModel.current.get(next) ?? 'default'
        const effort = effortSupported(nextEfforts, wanted) ? wanted : 'default'
        effortByModel.current.set(next, effort)
        commitModelSelection({
          next,
          effort,
          thinkingLevel,
          onChange,
          onThinkingLevelChange,
        })
        setOpen(false)
      }}
      onThinkingLevelChange={(next) => {
        playUiSound('tick')
        menuAnchor.labelWillChange()
        onThinkingLevelChange(next)
        if (safeValue) {
          effortByModel.current.set(safeValue, next)
          favorites.rememberEffort(safeValue, next)
        }
      }}
      onPinnedChange={favorites.arrange}
      onToggleFavorite={(id) =>
        favorites.toggle(
          id,
          id === safeValue
            ? thinkingLevel
            : (effortByModel.current.get(id) ?? 'default'),
        )
      }
      automatic={
        automatic && {
          label: automatic.label,
          onSelect: () => {
            playUiSound('switch')
            automatic.onSelect()
            setOpen(false)
          },
        }
      }
      onConfigureProvider={
        showProviderConfiguration ? openProviderConfiguration : undefined
      }
      onAddProvider={showProviderConfiguration ? openAddProvider : undefined}
      showReasoningEffort={showReasoningEffort}
      onEdit={() => {
        setOpen(false)
        setLibraryOpen(true)
      }}
    />
  )

  // The three pages stack in one grid cell: the active one is laid out
  // and the others slide away (`iii-ui-motion-picker-page`). Stacking
  // rather than absolute positioning gives each page the picker's whole
  // box, whose height never changes; the subpages mount only when open.
  // ⌘⇧E inside the menu: the Fast row names the chord, and the menu renders
  // outside the chat pane where the composer listens for it.
  const toggleFastInMenu = (event: KeyboardEvent<HTMLDivElement>) => {
    if (!handleSpeedChange || !bindingMatchesEvent(TOGGLE_FAST_BINDING, event))
      return false
    const next = toggledSpeed(selected, speed)
    if (!next) return false
    event.preventDefault()
    event.stopPropagation()
    handleSpeedChange(next)
    return true
  }
  const pickerPages = (
    // biome-ignore lint/a11y/noStaticElementInteractions: only shields its text fields' keys from the menu
    <div
      onKeyDown={(event) => {
        if (toggleFastInMenu(event)) return
        if (!mobileSheet) keepKeysInTextFields(event)
      }}
      className="grid min-h-0 flex-1 grid-cols-1 grid-rows-[minmax(0,1fr)] overflow-hidden"
    >
      <div
        data-active={activePage === 'models'}
        aria-hidden={activePage !== 'models'}
        inert={activePage !== 'models'}
        onKeyDown={mobileSheet ? undefined : stopMenuTabPropagation}
        className="iii-ui-motion-picker-page col-start-1 row-start-1 flex min-h-0 flex-col [--picker-page-offset:calc(var(--distance-base)*-1)]"
      >
        {modelsPage}
      </div>

      <div
        data-active={activePage === 'add-provider'}
        aria-hidden={activePage !== 'add-provider'}
        inert={activePage !== 'add-provider'}
        onKeyDown={stopMenuTabPropagation}
        className="iii-ui-motion-picker-page col-start-1 row-start-1 flex min-h-0 flex-col [--picker-page-offset:var(--distance-base)]"
      >
        {addProviderOpen ? (
          <>
            <PickerSubpageHeader
              title="Add a provider"
              description="Provider workers from the workers registry."
              backButtonRef={addProviderBackRef}
              onBack={closeAddProvider}
              backDisabled={addProviderBusy}
            />
            <AddProviderPanel
              disabled={disabled}
              onBusyChange={setAddProviderBusy}
              onConfigureProvider={
                showProviderConfiguration
                  ? openProviderConfiguration
                  : undefined
              }
            />
          </>
        ) : null}
      </div>

      <div
        data-active={activePage === 'provider'}
        aria-hidden={activePage !== 'provider'}
        inert={activePage !== 'provider'}
        onKeyDown={stopMenuTabPropagation}
        className="iii-ui-motion-picker-page col-start-1 row-start-1 flex min-h-0 flex-col [--picker-page-offset:var(--distance-base)]"
      >
        {renderedConfigurationProvider ? (
          <>
            <PickerSubpageHeader
              title={
                formatProviderLabel(renderedConfigurationProvider) ??
                renderedConfigurationProvider
              }
              description="Credentials and provider-specific settings."
              backButtonRef={providerBackRef}
              onBack={() =>
                configurationGuard.tryNavigate(() => {
                  returnFocusRef.current = configurationOriginRef.current
                  setConfigurationProvider(null)
                })
              }
            />
            <ProviderConfigurationPanel
              providerId={renderedConfigurationProvider}
              onDirtyChange={configurationGuard.setDirty}
            />
          </>
        ) : null}
      </div>
    </div>
  )

  return (
    <ProviderAccountsProvider value={accounts}>
      <span className={cn('flex min-w-0 items-center', className)}>
        {mobileSheet ? (
          <>
            {pickerTrigger}
            <BottomSheet open={open} onOpenChange={handleOpenChange}>
              <BottomSheetContent
                heading={sheetHeading}
                headerClassName={
                  activePage === 'models' ? undefined : 'sr-only'
                }
                closeLabel="Close model picker"
                className="h-[min(82dvh,720px)]"
              >
                {pickerPages}
              </BottomSheetContent>
            </BottomSheet>
          </>
        ) : (
          <DropdownMenu open={open} onOpenChange={handleOpenChange}>
            <DropdownMenuTrigger
              disabled={pickerDisabled}
              render={pickerTrigger}
            />

            <DropdownMenuContent
              anchor={menuAnchor}
              // The side is chosen once, when the picker opens (above the
              // trigger unless there is too little room there, as for a
              // quick-edit card near the top of the editor), and held while it
              // is open: a popup free to flip would jump between above and
              // below when the page around it moves.
              side={menuSide}
              collisionAvoidance={{
                side: 'none',
                align: 'shift',
                fallbackAxisSide: 'none',
              }}
              sideOffset={6}
              // The model chip ends the composer's row: the menu lines up
              // with its right edge and opens over the composer, instead of
              // running past the pane and being shoved against the window.
              align="end"
              collisionPadding={12}
              className={cn(
                NEUTRAL_SURFACE,
                'flex w-[min(400px,calc(100vw-24px))] flex-col overflow-hidden rounded-lg p-0',
                // One height for every page: the lists scroll inside it, so
                // opening All models, searching or a provider's settings
                // never resizes the box or moves its edge from under the
                // pointer. Never taller than the room beside the trigger.
                'h-[min(70vh,560px,var(--available-height))]',
              )}
            >
              {pickerPages}
            </DropdownMenuContent>
          </DropdownMenu>
        )}

        {detailsButton}

        <ModelLibraryDialog
          open={libraryOpen}
          onOpenChange={setLibraryOpen}
          value={safeValue ?? null}
          options={options}
          providers={presentProviders}
          pinned={favorites.pinned}
          thinkingLevel={thinkingLevel}
          onPinnedChange={favorites.arrange}
          onToggleFavorite={favorites.toggle}
          startsNewChats={harness === DEFAULT_HARNESS_ID}
          disabled={disabled}
        />

        {ctx && showRefresh ? (
          <IconButton
            label="refresh model list"
            tooltip="Refresh model list from providers"
            size="lg"
            disabled={ctx.refreshingModels || disabled}
            onClick={() => {
              void ctx.refreshModels()
            }}
            className="max-sm:size-control-touch"
          >
            <RefreshCw
              className={cn(
                'size-4 shrink-0',
                ctx.refreshingModels && 'animate-spin',
              )}
              aria-hidden
            />
          </IconButton>
        ) : null}
      </span>
    </ProviderAccountsProvider>
  )
}

interface ModelPickerPanelProps {
  value: ModelId | null
  options: ModelOption[]
  /** See `ModelPickerProps.harness`. */
  harness?: string
  thinkingLevel: ThinkingLevel
  onChange: (next: ModelId, thinkingLevel?: ThinkingLevel) => unknown
  onThinkingLevelChange: (next: ThinkingLevel) => void
  /** See `ModelPickerProps.speed`. */
  speed?: SpeedLevel
  onSpeedChange?: (next: SpeedLevel) => void
  onConfigureProvider?: (providerId: string) => void
  /** Opens the registry page; absent hides the add affordance. */
  onAddProvider?: () => void
  /** Render the effort slider under the list. Defaults on. */
  showReasoningEffort?: boolean
  /** Providers declared to the router; defaults to the chat context. */
  providers?: ProviderListEntry[]
  /** The row that stores no model; see `ModelPickerProps.automatic`. */
  automatic?: ModelPickerAutomatic
  disabled?: boolean
  loading?: boolean
  className?: string
  contentClassName?: string
  /** Put the caret in the filter on mount: the dropdown does, a sheet page
 that opens under a finger does not. */
  autoFocusFilter?: boolean
  /** The chat's model while its provider is missing; see `PinnedModelMenu`. */
  unavailableValue?: ModelId | null
}

/**
 * Inline model selector for an existing sheet page. It deliberately renders
 * no portal or overlay; the same catalog and effort rules power ModelPicker's
 * desktop dropdown and this mobile navigation surface.
 */
export function ModelPickerPanel({
  value,
  options,
  harness = DEFAULT_HARNESS_ID,
  thinkingLevel,
  onChange,
  onThinkingLevelChange,
  speed,
  onSpeedChange,
  onConfigureProvider,
  onAddProvider,
  showReasoningEffort = true,
  providers,
  automatic,
  disabled,
  loading,
  className,
  contentClassName,
  autoFocusFilter = false,
  unavailableValue,
}: ModelPickerPanelProps) {
  const ctx = useConversationsCtxOptional()
  const effortByModel = useRef(new Map<ModelId, ThinkingLevel>())
  // Type to filter, arrows to move, Enter to pick: the caret stays in the
  // filter the whole time, the way a command palette behaves, because forty
  // models across eight providers is a list you search, not one you scroll.
  const [filter, setFilter] = useState('')
  // `null` follows the selected model, so the picker opens with one highlight
  // (the choice itself) and arrows walk from there; typing or hovering pins
  // an explicit row.
  const [activeIndex, setActiveIndex] = useState<number | null>(null)
  const listRef = useRef<HTMLDivElement>(null)
  const favorites = useFavoriteModels(harness, options)
  const held = useHeldFavorites({ ...favorites, options })
  const optionsById = useMemo(
    () => new Map(options.map((option) => [option.id, option])),
    [options],
  )
  const safeValue = value != null && optionsById.has(value) ? value : undefined
  const selected = safeValue ? optionsById.get(safeValue) : undefined
  const selectedEfforts = useMemo(() => effortOptionsFor(selected), [selected])
  const presentProviders = providers ?? ctx?.presentProviders ?? []
  const providerById = new Map(
    presentProviders.map((provider) => [provider.id, provider]),
  )
  const accounts = useModelAccounts(presentProviders)
  const modelless = useModellessProviders(
    modellessCandidates(presentProviders, options),
  )
  const filterWords = filterWordsOf(filter)
  const searching = filterWords.length > 0
  const groups = buildProviderGroups({
    options,
    providers: presentProviders,
    modelless,
    words: filterWords,
  })
  // A search is one flat list, each row naming its provider (as on desktop).
  const searchRows = searching
    ? flattenSearchGroups(groups, presentProviders)
    : []
  const automaticRow =
    automatic && !loading && automaticMatches(automatic, filterWords)
      ? automatic
      : undefined
  const automaticSelected = automaticRow !== undefined && value == null
  // A favorite is listed twice, above the catalog and in it: the key names
  // the row, not the model.
  const favoriteOptions = searching
    ? []
    : held.shown.flatMap((entry) => optionsById.get(entry.id) ?? [])
  const visibleRows = [
    ...(automaticRow ? [{ key: AUTOMATIC_ROW, id: '' }] : []),
    ...favoriteOptions.map(({ id }) => ({ key: favoriteKey(id), id })),
    ...(searching
      ? searchRows.flatMap((row) => (row.kind === 'model' ? [row.option] : []))
      : groups.flatMap((group) => group.options)
    ).map(({ id }) => ({ key: id, id })),
  ]
  const resolvedActiveIndex =
    activeIndex ??
    Math.max(
      0,
      safeValue ? visibleRows.findIndex((row) => row.id === safeValue) : 0,
    )
  const activeRow =
    visibleRows[Math.min(resolvedActiveIndex, visibleRows.length - 1)]
  const activeKey = activeRow?.key
  const indexOfRow = (key: string) =>
    visibleRows.findIndex((row) => row.key === key)
  /** The effort a favorite's row applies; a catalog row applies none. */
  const effortOfRow = (key: string) =>
    held.shown.find((entry) => favoriteKey(entry.id) === key)?.effort

  useEffect(() => {
    if (!safeValue) return
    if (effortSupported(selectedEfforts, thinkingLevel)) {
      effortByModel.current.set(safeValue, thinkingLevel)
      return
    }
    if (thinkingLevel !== 'default') onThinkingLevelChange('default')
    effortByModel.current.set(safeValue, 'default')
  }, [safeValue, selectedEfforts, thinkingLevel, onThinkingLevelChange])

  useEffect(() => {
    if (!activeKey) return
    listRef.current
      ?.querySelector(`[data-model-row="${CSS.escape(activeKey)}"]`)
      ?.scrollIntoView({ block: 'nearest' })
  }, [activeKey])

  const onFilterKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (!FILTER_KEYS.includes(event.key)) return
    // Escape with a filter typed clears it; the menu closes on the next one.
    if (event.key === 'Escape') {
      if (filter === '') return
      event.preventDefault()
      event.stopPropagation()
      setFilter('')
      setActiveIndex(0)
      return
    }
    event.preventDefault()
    event.stopPropagation()
    if (event.key === 'Enter') {
      if (activeKey === AUTOMATIC_ROW) selectAutomatic()
      else if (activeRow) selectModel(activeRow.id, effortOfRow(activeRow.key))
      return
    }
    if (event.key === 'Home' || event.key === 'End') {
      setActiveIndex(event.key === 'Home' ? 0 : visibleRows.length - 1)
      return
    }
    if (visibleRows.length === 0) return
    const step = event.key === 'ArrowDown' ? 1 : -1
    setActiveIndex(
      (Math.min(resolvedActiveIndex, visibleRows.length - 1) +
        step +
        visibleRows.length) %
        visibleRows.length,
    )
  }

  function selectAutomatic() {
    if (!disabled && !loading) automaticRow?.onSelect()
  }

  function selectModel(next: ModelId, favoriteEffort?: ThinkingLevel) {
    if (disabled || loading) return
    const provider = providerById.get(providerForModel(next) ?? '')
    if (provider?.available === false || discoveryBlocksModels(provider)) return
    const nextModel = optionsById.get(next)
    const nextEfforts = effortOptionsFor(nextModel)
    const remembered =
      next === safeValue
        ? thinkingLevel
        : (favoriteEffort ?? effortByModel.current.get(next) ?? 'default')
    const nextEffort = effortSupported(nextEfforts, remembered)
      ? remembered
      : 'default'
    commitModelSelection({
      next,
      effort: nextEffort,
      thinkingLevel,
      onChange,
      onThinkingLevelChange,
    })
  }

  const rowClass =
    'flex min-h-11 w-full min-w-0 items-center gap-3 rounded-md px-2 py-1.5 text-left font-inter text-base text-ink hover:bg-surface-hover active:bg-surface-active focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-40 sm:min-h-8 sm:text-sm'

  /** One model row, the same in the catalog and the search: mark, name,
   *  who serves it, how it is paid for (and the account when there are
   *  several), the check. */
  const renderModelButton = (option: ModelOption, key: string) => {
    const providerId = providerForModel(option.id)
    const provider = providerById.get(providerId ?? '')
    const providerLabel = providerDisplayName(provider, providerId ?? '—')
    const unavailable =
      provider?.available === false || discoveryBlocksModels(provider)
    const selectedOption = option.id === safeValue
    const account = accountOf(accounts, providerId)
    return (
      <Pressable
        id={`model-option-${key}`}
        data-model-option={option.id}
        data-model-row={key}
        disabled={disabled || unavailable}
        onClick={() => selectModel(option.id, effortOfRow(key))}
        onMouseEnter={() => setActiveIndex(indexOfRow(key))}
        aria-pressed={selectedOption}
        title={modelIdentityTitle({
          modelLabel: formatModelLabel(option.label),
          providerLabel,
          kind: connectionKindOf(providerId, provider, account),
          account,
        })}
        // The wash is the whole row's, star included.
        className={cn(rowClass, 'hover:bg-transparent active:bg-transparent')}
      >
        <ModelMark
          modelId={option.id}
          modelLabel={option.label}
          providerIconSvg={provider?.icon_svg}
          providerLabel={providerLabel}
          providerId={providerId}
          className="text-ink-faint"
        />
        <span className="min-w-0 truncate">
          {formatModelLabel(option.label)}
        </span>
        <ModelIdentityMeta
          providerId={providerId}
          providerLabel={providerLabel}
          provider={provider}
          account={account}
          className="mr-auto"
        />
        {selectedOption ? (
          <Check className="size-4 shrink-0 text-ink" aria-hidden />
        ) : null}
      </Pressable>
    )
  }

  /** The button and its star; the key tells a favorite's row from the catalog's. */
  const renderModelRow = (option: ModelOption, key: string = option.id) => (
    <div
      key={key}
      className={cn(
        'group/model-row flex min-w-0 items-center rounded-md hover:bg-surface-hover',
        // Hover and keyboard focus share the lighter wash; the selected
        // row keeps the stronger one, so the choice stays legible while
        // the pointer roams.
        option.id === safeValue
          ? 'bg-surface-selected hover:bg-surface-active'
          : key === activeKey && 'bg-surface-hover',
      )}
    >
      {renderModelButton(option, key)}
      <FavoriteStar
        label={formatModelLabel(option.label)}
        starred={isPinned(favorites.pinned, option.id)}
        touch
        disabled={disabled}
        onToggle={() => {
          setActiveIndex(indexOfRow(key))
          held.hold()
          favorites.toggle(
            option.id,
            option.id === safeValue
              ? thinkingLevel
              : (effortByModel.current.get(option.id) ?? 'default'),
          )
        }}
      />
    </div>
  )

  const renderConfigureRow = (providerId: string) => {
    if (!onConfigureProvider) return null
    const provider = providerById.get(providerId)
    const label = providerDisplayName(provider, providerId)
    return (
      <Pressable
        key={`configure:${providerId}`}
        data-configure-provider={providerId}
        disabled={disabled}
        onClick={() => onConfigureProvider(providerId)}
        className={rowClass}
      >
        <ProviderIcon
          iconSvg={provider?.icon_svg}
          label={label}
          providerId={providerId}
          className="text-ink-faint"
        />
        <span className="min-w-0 flex-1 truncate">Configure {label}</span>
        <ChevronRight className="size-4 shrink-0 text-ink-faint" aria-hidden />
      </Pressable>
    )
  }

  const renderNotice = (providerId: string) => {
    const provider = providerById.get(providerId)
    return provider?.discovery ? (
      <XaiDiscoveryStatus
        key={`notice:${providerId}`}
        status={provider.discovery}
        onRetry={ctx ? () => ctx.refreshModels('xai') : undefined}
        unavailable={provider.available === false}
        flat
      />
    ) : null
  }

  const unavailableRow =
    unavailableValue && !searching ? (
      <div
        data-model-unavailable={unavailableValue}
        className="mb-2 flex min-h-11 w-full min-w-0 items-center gap-3 rounded-md bg-surface-selected px-2 py-1.5 font-inter text-base text-ink sm:min-h-8 sm:text-sm"
      >
        <ModelMark
          modelId={unavailableValue}
          modelLabel={modelNameFromId(unavailableValue)}
          providerIconSvg={
            providerById.get(providerForModel(unavailableValue) ?? '')?.icon_svg
          }
          providerLabel={providerDisplayName(
            providerById.get(providerForModel(unavailableValue) ?? ''),
            providerForModel(unavailableValue) ?? '—',
          )}
          providerId={providerForModel(unavailableValue)}
          className="text-ink-faint"
        />
        <span className="min-w-0 truncate">
          {modelNameFromId(unavailableValue)}
        </span>
        <ModelIdentityMeta
          providerId={providerForModel(unavailableValue)}
          providerLabel={providerDisplayName(
            providerById.get(providerForModel(unavailableValue) ?? ''),
            providerForModel(unavailableValue) ?? '—',
          )}
          provider={providerById.get(providerForModel(unavailableValue) ?? '')}
          account={accountOf(accounts, providerForModel(unavailableValue))}
        />
        <span className="ml-auto shrink-0 text-warn">Unavailable</span>
        <Check className="size-4 shrink-0 text-ink" aria-hidden />
      </div>
    ) : null

  return (
    <div className={cn('flex min-h-0 flex-1 flex-col', className)}>
      {/* Add a provider sits beside the search, always in view: at the foot
 of a long catalog it was a scroll away and easy to miss on a phone. */}
      <div className="flex shrink-0 items-center gap-2 px-3 pb-2">
        <input
          type="search"
          value={filter}
          onChange={(event) => {
            setFilter(event.target.value)
            setActiveIndex(0)
          }}
          onKeyDown={onFilterKeyDown}
          // biome-ignore lint/a11y/noAutofocus: the dropdown opened to pick a model; typing is the fastest way to one
          autoFocus={autoFocusFilter}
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
          className="h-control-md min-w-0 flex-1 rounded-md bg-surface px-3 font-inter text-sm text-ink outline-none placeholder:text-ink-faint focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50"
        />
        {onAddProvider ? (
          <Button
            type="button"
            // Same height and soft fill as the search beside it.
            variant="muted"
            aria-label="Add a provider"
            disabled={disabled}
            onClick={onAddProvider}
            className="shrink-0"
          >
            <Plus aria-hidden />
            Add provider
          </Button>
        ) : null}
      </div>
      <div
        id="model-picker-list"
        ref={listRef}
        className={cn(
          'relative min-h-0 flex-1 overflow-y-auto px-2 pb-2',
          contentClassName,
        )}
      >
        {automaticRow ? (
          <Pressable
            id={`model-option-${AUTOMATIC_ROW}`}
            data-model-option={AUTOMATIC_ROW}
            data-model-row={AUTOMATIC_ROW}
            disabled={disabled}
            onClick={selectAutomatic}
            onMouseEnter={() => setActiveIndex(0)}
            aria-pressed={automaticSelected}
            className={cn(
              'flex min-h-11 w-full min-w-0 items-center gap-3 rounded-md px-2 py-1.5 text-left font-inter text-base text-ink hover:bg-surface-hover active:bg-surface-active focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-40 sm:min-h-8 sm:text-sm',
              automaticSelected
                ? 'bg-surface-selected hover:bg-surface-active'
                : activeKey === AUTOMATIC_ROW && 'bg-surface-hover',
              groups.length > 0 && 'mb-2',
            )}
          >
            <span className="min-w-0 flex-1 truncate">
              {automaticRow.label}
            </span>
            {automaticSelected ? (
              <Check className="size-4 shrink-0 text-ink" aria-hidden />
            ) : null}
          </Pressable>
        ) : null}
        {unavailableRow}
        {!loading && favoriteOptions.length > 0 ? (
          <section aria-label="Favorites" data-model-favorites className="pb-2">
            <h3 className="flex h-8 items-center px-2 font-inter text-xs font-medium text-ink-faint">
              Favorites
            </h3>
            {favoriteOptions.map((option) =>
              renderModelRow(option, favoriteKey(option.id)),
            )}
          </section>
        ) : null}
        {loading ? (
          <div className="px-2 py-3 font-inter text-sm text-ink-faint">
            Loading model catalog…
          </div>
        ) : searching && searchRows.length > 0 ? (
          searchRows.map((row) =>
            row.kind === 'model'
              ? renderModelRow(row.option)
              : row.kind === 'configure'
                ? renderConfigureRow(row.providerId)
                : renderNotice(row.providerId),
          )
        ) : groups.length === 0 || searching ? (
          automaticRow && filterWords.length > 0 ? null : (
            <div className="px-2 py-3 font-inter text-sm text-ink-faint">
              {filterWords.length > 0
                ? `No model matches "${filter.trim()}".`
                : onAddProvider
                  ? 'No providers yet. Add one from the registry to get models.'
                  : 'No models are configured.'}
            </div>
          )
        ) : (
          groups.map((group) => {
            const provider = providerById.get(group.label)
            const { providerLabel, unavailable, configured, catalogIsUsable } =
              providerGroupState(group, provider)
            return (
              <section
                key={group.label}
                aria-label={providerLabel}
                data-provider-group={group.label}
                className="pt-2 first:pt-0"
              >
                {/* The group label: the provider's mark and its own name
                    (`Anthropic`, `Claude Code`), so the same
 model family under two credentials reads as two. */}
                <div className="flex h-8 items-center justify-between gap-3 px-2">
                  <h3 className="flex min-w-0 items-center gap-2 font-inter text-xs font-medium text-ink-faint">
                    <ProviderIcon
                      iconSvg={provider?.icon_svg}
                      label={providerLabel}
                      providerId={group.label}
                      className="text-ink-faint"
                    />
                    <span className="min-w-0 truncate">{providerLabel}</span>
                  </h3>
                  {(configured || catalogIsUsable) && onConfigureProvider ? (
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
                {!catalogIsUsable && !configured && onConfigureProvider ? (
                  <Pressable
                    disabled={disabled}
                    onClick={() => onConfigureProvider(group.label)}
                    className="flex min-h-14 w-full min-w-0 items-center gap-3 rounded-md px-2 py-2 text-left font-inter text-base text-ink hover:bg-surface-hover focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-40 sm:min-h-12 sm:text-sm"
                  >
                    <span className="flex min-w-0 flex-1 flex-col">
                      <span className="font-medium">Configure provider</span>
                      <span className="text-xs leading-relaxed text-ink-faint">
                        Add credentials and provider settings.
                      </span>
                    </span>
                    <ChevronRight
                      className="size-4 shrink-0 text-ink-faint"
                      aria-hidden
                    />
                  </Pressable>
                ) : catalogIsUsable ? (
                  group.options.map((option) => renderModelRow(option))
                ) : group.label === 'xai' && provider?.discovery ? null : (
                  <div className="px-2 py-2 font-inter text-sm text-ink-faint">
                    {unavailable
                      ? 'Provider not loaded.'
                      : (provider?.credential_error ??
                        (configured
                          ? 'No models with this key. Configure to check it.'
                          : 'No models available.'))}
                  </div>
                )}
              </section>
            )
          })
        )}
      </div>

      {showReasoningEffort ? (
        <div className="shrink-0 bg-surface px-3 py-3 sm:py-2.5">
          {selected && selectedEfforts.length > 1 ? (
            <ReasoningEffortSlider
              options={selectedEfforts}
              value={thinkingLevel}
              onChange={(next) => {
                onThinkingLevelChange(next)
                if (safeValue) favorites.rememberEffort(safeValue, next)
              }}
              disabled={disabled || loading}
            />
          ) : (
            <div className="flex min-h-6 items-baseline justify-between gap-3">
              <span className="font-inter text-sm font-medium text-ink-faint">
                Reasoning effort
              </span>
              <span className="font-inter text-sm text-ink-faint">
                {selected ? 'Fixed for this model' : 'Choose a model to adjust'}
              </span>
            </div>
          )}
          {selected && onSpeedChange ? (
            <SpeedControl
              speeds={speedOptionsFor(selected)}
              value={effectiveSpeed(selected, speed)}
              onChange={onSpeedChange}
              disabled={disabled || loading}
              className="mt-3 border-t border-edge pt-2.5 sm:mt-2.5 sm:pt-2"
            />
          ) : null}
        </div>
      ) : null}
    </div>
  )
}
