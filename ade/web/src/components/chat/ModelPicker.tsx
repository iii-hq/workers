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
  type CSSProperties,
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
  useCallback,
  useEffect,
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
import { SearchField } from '@/components/ui/SearchField'
import { SheetPage } from '@/components/ui/SheetNavigation'
import { useKeyboardLift } from '@/hooks/use-keyboard-lift'
import { SHEET_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { useModelAccounts } from '@/hooks/use-provider-accounts-value'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { bindingMatchesEvent } from '@/lib/keybindings/bindings'
import {
  discoveryBlocksModels,
  type ProviderListEntry,
} from '@/lib/models-catalog'
import { NEUTRAL_SURFACE } from '@/lib/neutral-surface'
import {
  PINNED_MODELS_MAX,
  type PinnedModel,
  resolvePinnedModels,
  savePinnedModels,
  usePinnedModels,
  withPinnedEffort,
} from '@/lib/pinned-models'
import { accountOf, ProviderAccountsProvider } from '@/lib/provider-accounts'
import { connectionKindOf } from '@/lib/provider-connection'
import { saveLastModel, saveLastThinkingLevel } from '@/lib/storage'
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
import {
  ModelDetails,
  ModelDetailsPopover,
  type ModelDetailsProps,
} from './ModelDetailsPopover'
import {
  ConnectionIcon,
  ModelIdentityMeta,
  modelIdentityTitle,
} from './ModelIdentity'
import { ModelLibraryDialog } from './ModelLibraryDialog'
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
import { effortStopLabel } from './ReasoningEffortSlider'
import {
  effectiveSpeed,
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

interface PickerSubpageProps {
  title: string
  /** The provider's logo, before its name. */
  icon?: ReactNode
  description?: string
  onBack: () => void
  /** The menu's back button, focused when the page opens (a sheet page
   *  focuses its own). */
  backButtonRef?: RefObject<HTMLButtonElement | null>
  /** Held while the page waits on something (an add opening its settings). */
  backDisabled?: boolean
  /** In the phone's sheet, where a page is a `SheetPage`. */
  sheet: boolean
  children: ReactNode
}

/** A page of the picker behind its models: a back arrow, what it is, and
 *  its content, which scrolls inside itself. */
function PickerSubpage({
  title: name,
  icon,
  description,
  onBack,
  backButtonRef,
  backDisabled,
  sheet,
  children,
}: PickerSubpageProps) {
  const title = icon ? (
    <span className="flex items-center gap-2">
      {icon}
      {name}
    </span>
  ) : (
    name
  )
  if (sheet) {
    return (
      <SheetPage
        title={title}
        description={description}
        // The sheet names itself after the page (`sheetHeading`).
        dialogSemantics={false}
        onBack={onBack}
        backLabel="back to models"
        backDisabled={backDisabled}
        contentClassName="flex flex-col overflow-hidden"
      >
        <div className="flex min-h-0 flex-1 flex-col border-t border-edge">
          {children}
        </div>
      </SheetPage>
    )
  }
  return (
    <>
      <div className="flex shrink-0 items-start gap-2 border-b border-edge px-3 py-2.5">
        <IconButton
          ref={backButtonRef}
          label="back to models"
          tooltip="Back to models"
          disabled={backDisabled}
          onClick={onBack}
        >
          <ArrowLeft className="size-4 shrink-0" aria-hidden />
        </IconButton>
        <div className="min-w-0 flex-1">
          <h2 className="font-inter text-base font-semibold text-ink">
            {title}
          </h2>
          {description ? (
            <p className="font-inter text-body text-pretty text-ink-faint">
              {description}
            </p>
          ) : null}
        </div>
      </div>
      {children}
    </>
  )
}

/** Mounted inside the sheet, so its ref is set when the hook reads it. */
function KeyboardLift({ sheet }: { sheet: RefObject<HTMLElement | null> }) {
  useKeyboardLift(sheet)
  return null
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

type PickerPage = 'models' | 'details' | 'provider' | 'add-provider'

export function ModelPicker({
  value,
  options,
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
  const mobileSheet = useMediaQuery(SHEET_QUERY)
  const [open, setOpen] = useState(false)
  const triggerRef = useRef<HTMLButtonElement>(null)
  const sheetRef = useRef<HTMLDivElement>(null)
  const consumedOpenRequestRef = useRef(openRequest)
  const [configurationProvider, setConfigurationProvider] = useState<
    string | null
  >(null)
  const [renderedConfigurationProvider, setRenderedConfigurationProvider] =
    useState<string | null>(null)
  const [addProviderOpen, setAddProviderOpen] = useState(false)
  // The sheet's page on what the chosen model runs on. The settings opened
  // from it go back to it.
  const [detailsOpen, setDetailsOpen] = useState(false)
  // The library dialog behind Manage models: every model, the five slots.
  const [libraryOpen, setLibraryOpen] = useState(false)
  const [menuSide, setMenuSide] = useState<'top' | 'bottom'>('top')
  // An add on the Add a provider page waiting to open the new provider's
  // settings holds the page's back button meanwhile.
  const [addProviderBusy, setAddProviderBusy] = useState(false)
  const configurationGuard = useUnsavedGuard()
  // The favorites: up to five, remembered per model with the effort they
  // were last used at; pinned and arranged in the library dialog.
  const storedPinned = usePinnedModels()
  const effortByModel = useRef(new Map<ModelId, ThinkingLevel>())
  const providerBackRef = useRef<HTMLButtonElement | null>(null)
  const addProviderBackRef = useRef<HTMLButtonElement | null>(null)
  const configurationOriginRef = useRef<HTMLElement | null>(null)
  const addProviderOriginRef = useRef<HTMLElement | null>(null)
  const detailsOriginRef = useRef<HTMLElement | null>(null)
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
        onSpeedChange(next)
      }
    : undefined
  const pinned = useMemo(
    () => resolvePinnedModels(storedPinned, options, safeValue ?? null),
    [storedPinned, options, safeValue],
  )
  /* New chats follow the last chat's model; putting a different model in
     the Default slot is the person choosing it, so the next chat starts there. */
  const savePinned = useCallback(
    (list: PinnedModel[] | null) => {
      savePinnedModels(list)
      const first = list?.[0]
      if (first && first.id !== pinned[0]?.id) {
        saveLastModel(first.id)
        saveLastThinkingLevel(first.effort)
      }
    },
    [pinned],
  )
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
    setDetailsOpen(false)
    setOpen(true)
  }, [openRequest, pickerDisabled])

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
      : detailsOpen
        ? 'details'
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
    if (returnFocus) {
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
      setMenuSide(pickMenuSide(triggerRef.current))
      setOpen(true)
      return
    }
    configurationGuard.tryNavigate(() => {
      setOpen(false)
      setConfigurationProvider(null)
      setAddProviderOpen(false)
      setDetailsOpen(false)
    })
  }

  function closeProviderConfiguration() {
    configurationGuard.tryNavigate(() => {
      returnFocusRef.current = configurationOriginRef.current
      setConfigurationProvider(null)
    })
  }

  function openProviderConfiguration(providerId: string) {
    configurationOriginRef.current = rememberActiveElement()
    setAddProviderOpen(false)
    setRenderedConfigurationProvider(providerId)
    setConfigurationProvider(providerId)
  }

  const configurationLabel = renderedConfigurationProvider
    ? (formatProviderLabel(renderedConfigurationProvider) ??
      renderedConfigurationProvider)
    : 'Provider configuration'
  // Names the sheet for assistive tech on every page; drawn on the first.
  const sheetHeading = {
    models: 'Model',
    details: shownName ?? 'Model',
    'add-provider': 'Add a provider',
    provider: configurationLabel,
  }[activePage]

  const details: ModelDetailsProps | null =
    shownName && provider.id
      ? {
          modelId: shownId ?? null,
          modelLabel: shownName,
          providerId: provider.id,
          providerLabel: provider.label,
          provider: providerEntry,
          account,
          unavailable: Boolean(unavailableValue),
        }
      : null

  // The composer's model chip: an info button right beside the model (with
  // the account's dot when the provider has several); a click opens the
  // details (provider, login method, account, status). In a sheet they are
  // a page of it instead, from the chosen row.
  const detailsButton =
    subtle && details && !mobileSheet ? (
      <ModelDetailsPopover
        {...details}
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
      data-model-trigger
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

  const changeThinkingLevel = (next: ThinkingLevel) => {
    playUiSound('tick')
    onThinkingLevelChange(next)
    if (!safeValue) return
    effortByModel.current.set(safeValue, next)
    // A favorite remembers the effort it is used at.
    if (pinned.some((entry) => entry.id === safeValue)) {
      savePinnedModels(withPinnedEffort(pinned, safeValue, next))
    }
  }
  const openLibrary = () => {
    setOpen(false)
    setLibraryOpen(true)
  }

  // The models page: the sheet lists the favorites and the whole catalog on
  // one page; the desktop menu is the favorites, with the catalog folded
  // under All models.
  const modelsPage = mobileSheet ? (
    <ModelPickerPanel
      value={value}
      unavailableValue={unavailableValue}
      options={options}
      thinkingLevel={thinkingLevel}
      onChange={(next, effort) => {
        playUiSound('switch')
        const result = onChange(next, effort)
        if (result instanceof Promise) setOpen(false)
        return result
      }}
      onThinkingLevelChange={changeThinkingLevel}
      speed={speed}
      onSpeedChange={handleSpeedChange}
      providers={presentProviders}
      // A catalog no longer than the favorites can be needs none picked out.
      pinned={
        storedPinned !== null || options.length > PINNED_MODELS_MAX
          ? pinned
          : undefined
      }
      onManage={openLibrary}
      onDetails={
        details
          ? () => {
              detailsOriginRef.current = rememberActiveElement()
              setDetailsOpen(true)
            }
          : undefined
      }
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
      value={safeValue ?? null}
      unavailableValue={unavailableValue}
      automaticSelected={value == null}
      options={options}
      providers={presentProviders}
      pinned={pinned}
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
      onThinkingLevelChange={changeThinkingLevel}
      onPinnedChange={savePinned}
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
      onEdit={openLibrary}
    />
  )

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
  // The pages stack in one grid cell: the active one is laid out and the
  // others slide away (`iii-ui-motion-picker-page`). Stacking rather than
  // absolute positioning lets the models page size the popover or the sheet
  // to its rows, and it keeps its scroll and its search behind a subpage.
  // The subpages mount only when open, so they add no height until then.
  const stackPage = (page: PickerPage, children: ReactNode) => (
    <div
      data-active={activePage === page}
      aria-hidden={activePage !== page}
      inert={activePage !== page}
      onKeyDown={
        mobileSheet && page === 'models' ? undefined : stopMenuTabPropagation
      }
      className={cn(
        'iii-ui-motion-picker-page col-start-1 row-start-1 flex min-h-0 min-w-0 flex-col',
        page === 'models'
          ? '[--picker-page-offset:calc(var(--distance-base)*-1)]'
          : '[--picker-page-offset:var(--distance-base)]',
      )}
    >
      {children}
    </div>
  )
  const pickerPages = (
    // biome-ignore lint/a11y/noStaticElementInteractions: only shields its text fields' keys from the menu
    <div
      onKeyDown={(event) => {
        if (toggleFastInMenu(event)) return
        if (!mobileSheet) keepKeysInTextFields(event)
      }}
      className="grid min-h-0 flex-1 grid-cols-1 grid-rows-[minmax(0,1fr)] overflow-hidden"
    >
      {stackPage('models', modelsPage)}
      {stackPage(
        'details',
        mobileSheet && detailsOpen && details ? (
          <PickerSubpage
            sheet
            title={details.modelLabel}
            onBack={() => {
              returnFocusRef.current = detailsOriginRef.current
              setDetailsOpen(false)
            }}
          >
            <ModelDetails
              {...details}
              page
              onNavigate={() => setOpen(false)}
              onConfigureProvider={
                showProviderConfiguration
                  ? openProviderConfiguration
                  : undefined
              }
            />
          </PickerSubpage>
        ) : null,
      )}
      {stackPage(
        'add-provider',
        addProviderOpen ? (
          <PickerSubpage
            sheet={mobileSheet}
            title="Add a provider"
            description="Provider workers from the workers registry."
            backButtonRef={addProviderBackRef}
            onBack={closeAddProvider}
            backDisabled={addProviderBusy}
          >
            <AddProviderPanel
              disabled={disabled}
              onBusyChange={setAddProviderBusy}
              onConfigureProvider={
                showProviderConfiguration
                  ? openProviderConfiguration
                  : undefined
              }
            />
          </PickerSubpage>
        ) : null,
      )}
      {stackPage(
        'provider',
        renderedConfigurationProvider ? (
          <PickerSubpage
            sheet={mobileSheet}
            title={configurationLabel}
            icon={
              <ProviderIcon
                iconSvg={
                  presentProviders.find(
                    (entry) => entry.id === renderedConfigurationProvider,
                  )?.icon_svg
                }
                label={configurationLabel}
                providerId={renderedConfigurationProvider}
                className="size-4.5"
              />
            }
            description="Credentials and provider-specific settings."
            backButtonRef={providerBackRef}
            onBack={closeProviderConfiguration}
          >
            <ProviderConfigurationPanel
              providerId={renderedConfigurationProvider}
              onDirtyChange={configurationGuard.setDirty}
            />
          </PickerSubpage>
        ) : null,
      )}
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
                ref={sheetRef}
                heading={sheetHeading}
                headerClassName={
                  activePage === 'models' ? undefined : 'sr-only'
                }
                closeLabel="Close model picker"
              >
                <KeyboardLift sheet={sheetRef} />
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
              // The side is chosen once, when the picker opens (above the
              // trigger unless there is too little room there, as for a
              // quick-edit card near the top of the editor), and held while it
              // is open: the list changes height as you type, and a popup free
              // to flip jumped between above and below with each keystroke.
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
                // Sized to its rows around the favorites (an open All
                // models fills it and scrolls inside); the provider pages
                // take the full height so their lists scroll inside. Never
                // taller than the room beside the trigger.
                activePage !== 'models'
                  ? 'h-[min(70vh,560px,var(--available-height))]'
                  : 'max-h-[min(70vh,560px,var(--available-height))]',
              )}
            >
              {pickerPages}
            </DropdownMenuContent>
          </DropdownMenu>
        )}

        {detailsButton}

        <ModelLibraryDialog
          open={libraryOpen}
          onOpenChange={(next) => {
            setLibraryOpen(next)
            // On a phone the library was a step into the sheet: leaving it
            // goes back there.
            if (!next && mobileSheet) setOpen(true)
          }}
          value={safeValue ?? null}
          options={options}
          providers={presentProviders}
          pinned={pinned}
          thinkingLevel={thinkingLevel}
          onPinnedChange={savePinned}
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
  thinkingLevel: ThinkingLevel
  onChange: (next: ModelId, thinkingLevel?: ThinkingLevel) => unknown
  onThinkingLevelChange: (next: ThinkingLevel) => void
  /** See `ModelPickerProps.speed`. */
  speed?: SpeedLevel
  onSpeedChange?: (next: SpeedLevel) => void
  onConfigureProvider?: (providerId: string) => void
  /** Opens the registry page; absent hides the add affordance. */
  onAddProvider?: () => void
  /** The favorites, over the catalog; absent lists the catalog alone. */
  pinned?: readonly PinnedModel[]
  /** Open the library, where the favorites are pinned and arranged. */
  onManage?: () => void
  /** Open the page on what the chosen model runs on. */
  onDetails?: () => void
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

/** One row the arrows walk. A model can be a favorite AND in the catalog, so
 *  the key, not the model id, names the row. */
interface PanelRow {
  key: string
  id: ModelId
  /** A favorite's own effort; `undefined` lets the panel remember. */
  effort?: ThinkingLevel
}

const PANEL_ROW =
  'flex min-h-11.5 w-full min-w-0 items-center gap-2.5 rounded-md px-3 text-left text-ink hover:bg-surface-hover active:bg-surface-active focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-40'

/** Five rows: a search never leaves a shorter list than this. */
const PANEL_MIN_SEARCH_HEIGHT = 5 * 46

/**
 * The model list of a phone's sheet: the search, the favorites with the
 * effort each was last used at, the whole catalog under its providers with
 * what each model reads and costs, and the effort and speed at the foot. It
 * renders no portal or overlay, so it is a page of whatever sheet holds it.
 */
export function ModelPickerPanel({
  value,
  options,
  thinkingLevel,
  onChange,
  onThinkingLevelChange,
  speed,
  onSpeedChange,
  onConfigureProvider,
  onAddProvider,
  pinned,
  onManage,
  onDetails,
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
  // The list's height when a search began: results scroll inside it, so the
  // sheet never jumps as the filter narrows or widens them.
  const [heldHeight, setHeldHeight] = useState<number | null>(null)
  const listRef = useRef<HTMLDivElement>(null)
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
  // The chosen model is always among the favorites: one an agent profile
  // picked, say, leads them.
  const favorites: PanelRow[] =
    searching || !pinned
      ? []
      : [
          ...(safeValue && !pinned.some((entry) => entry.id === safeValue)
            ? [{ id: safeValue }]
            : []),
          ...pinned.filter((entry) => optionsById.has(entry.id)),
        ].map((entry) => ({ ...entry, key: `fav:${entry.id}` }))
  const visibleRows: PanelRow[] = [
    ...(automaticRow ? [{ key: AUTOMATIC_ROW, id: '' }] : []),
    ...favorites,
    ...(searching
      ? searchRows.flatMap((row) =>
          row.kind === 'model'
            ? [{ key: row.option.id, id: row.option.id }]
            : [],
        )
      : groups.flatMap((group) =>
          group.options.map((option) => ({ key: option.id, id: option.id })),
        )),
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

  // Escape is the search field's own: it clears a typed filter and leaves an
  // empty one's to the sheet.
  const onFilterKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (event.key === 'Escape' || !FILTER_KEYS.includes(event.key)) return
    event.preventDefault()
    event.stopPropagation()
    if (event.key === 'Enter') {
      if (activeKey === AUTOMATIC_ROW) selectAutomatic()
      else if (activeRow) selectModel(activeRow)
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

  function selectModel({ id: next, effort }: Omit<PanelRow, 'key'>) {
    if (disabled || loading) return
    const provider = providerById.get(providerForModel(next) ?? '')
    if (provider?.available === false || discoveryBlocksModels(provider)) return
    const nextModel = optionsById.get(next)
    const nextEfforts = effortOptionsFor(nextModel)
    const remembered = effort ?? effortByModel.current.get(next) ?? 'default'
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

  /** Who serves a model and how it is paid for, as every row needs it. */
  const identityOf = (id: ModelId) => {
    const providerId = providerForModel(id)
    const provider = providerById.get(providerId ?? '')
    return {
      providerId,
      provider,
      providerLabel: providerDisplayName(provider, providerId ?? '—'),
      account: accountOf(accounts, providerId),
    }
  }

  /**
   * One model. In the favorites it says who serves it and its effort; under
   * its provider, what it reads and costs; in a search, all of it on a
   * second line. The chosen one is checked, and its details are one tap away
   * the first time it appears.
   */
  const renderModelRow = (
    option: ModelOption,
    row: PanelRow,
    place: 'favorite' | 'group' | 'search',
  ) => {
    const { providerId, provider, providerLabel, account } = identityOf(
      option.id,
    )
    const chosen = option.id === safeValue
    const name = formatModelLabel(option.label)
    const details =
      chosen &&
      onDetails &&
      (place === 'favorite' || (place === 'group' && favorites.length === 0))
    const meta = (
      <ModelIdentityMeta
        providerId={providerId}
        providerLabel={providerLabel}
        provider={provider}
        account={account}
        accountStyle="dot"
        className={place === 'search' ? 'text-body' : 'text-sm'}
      />
    )
    const facts = (
      <ModelFacts
        option={option}
        providerId={providerId}
        provider={provider}
        account={account}
      />
    )
    return (
      <div key={row.key} className="relative">
        <Pressable
          id={`model-option-${row.key}`}
          data-model-option={option.id}
          data-model-row={row.key}
          disabled={
            disabled ||
            provider?.available === false ||
            discoveryBlocksModels(provider)
          }
          onClick={() => selectModel(row)}
          onMouseEnter={() =>
            setActiveIndex(visibleRows.findIndex((it) => it.key === row.key))
          }
          aria-pressed={chosen}
          title={modelIdentityTitle({
            modelLabel: name,
            providerLabel,
            kind: connectionKindOf(providerId, provider, account),
            account,
          })}
          className={cn(
            PANEL_ROW,
            // Hover and keyboard focus share the lighter wash; the selected
            // row keeps the stronger one, so the choice stays legible while
            // the pointer roams.
            chosen
              ? 'bg-surface-selected hover:bg-surface-active'
              : row.key === activeKey && 'bg-surface-hover',
            place === 'search' && 'min-h-14 gap-3 py-1.5',
            details && 'pr-22',
          )}
        >
          <ModelMark
            modelId={option.id}
            modelLabel={option.label}
            providerIconSvg={provider?.icon_svg}
            providerLabel={providerLabel}
            providerId={providerId}
            className="size-4.5"
          />
          {place === 'search' ? (
            <span className="flex min-w-0 flex-1 flex-col">
              <span className="truncate">{name}</span>
              <span className="flex min-w-0 items-center gap-2">
                {meta}
                {facts}
              </span>
            </span>
          ) : (
            <>
              <span className="min-w-0 truncate">{name}</span>
              {place === 'favorite' ? meta : null}
              <span className="flex-1" />
              {place === 'group' ? (
                facts
              ) : chosen || !showReasoningEffort ? null : (
                <span className="shrink-0 text-sm text-ink-faint">
                  {effortStopLabel(row.effort ?? 'default')}
                </span>
              )}
            </>
          )}
          {chosen ? (
            <Check className="size-4.5 shrink-0 text-ink" aria-hidden />
          ) : null}
        </Pressable>
        {details ? (
          <Button
            type="button"
            variant="ghost"
            size="touch"
            aria-label={`Details of ${name}`}
            onClick={onDetails}
            className="absolute top-px right-0"
          >
            Details
          </Button>
        ) : null}
      </div>
    )
  }

  const renderConfigureRow = (providerId: string, label: string) => (
    <Pressable
      key={`configure:${providerId}`}
      data-configure-provider={providerId}
      disabled={disabled}
      onClick={() => onConfigureProvider?.(providerId)}
      className={PANEL_ROW}
    >
      <ProviderIcon
        iconSvg={providerById.get(providerId)?.icon_svg}
        label={label}
        providerId={providerId}
        className="size-4.5"
      />
      <span className="min-w-0 flex-1 truncate">Configure {label}</span>
      <ChevronRight className="size-4 shrink-0 text-ink-faint" aria-hidden />
    </Pressable>
  )

  const renderNotice = (providerId: string, flat = false) => {
    const provider = providerById.get(providerId)
    return provider?.discovery ? (
      <XaiDiscoveryStatus
        key={`notice:${providerId}`}
        status={provider.discovery}
        onRetry={ctx ? () => ctx.refreshModels('xai') : undefined}
        unavailable={provider.available === false}
        flat={flat}
      />
    ) : null
  }

  const renderUnavailable = (id: ModelId) => {
    const name = modelNameFromId(id)
    const { providerId, provider, providerLabel, account } = identityOf(id)
    return (
      <div
        data-model-unavailable={id}
        className="mb-2 flex flex-col gap-1 rounded-md bg-surface-selected py-2.5 pr-3 pl-3"
      >
        <div className="flex min-w-0 items-center gap-2.5">
          <ModelMark
            modelId={id}
            modelLabel={name}
            providerIconSvg={provider?.icon_svg}
            providerLabel={providerLabel}
            providerId={providerId}
            className="size-4.5"
          />
          <span className="min-w-0 truncate">{name}</span>
          <ModelIdentityMeta
            providerId={providerId}
            providerLabel={providerLabel}
            provider={provider}
            account={account}
            accountStyle="dot"
            className="text-sm"
          />
          <NeedsNote className="ml-auto text-sm">Unavailable</NeedsNote>
          <Check className="size-4.5 shrink-0 text-ink" aria-hidden />
        </div>
        <p className="text-body text-ink-faint">
          The provider is not responding. The chat stays on this model until you
          pick another.
        </p>
      </div>
    )
  }

  const renderGroup = (group: (typeof groups)[number]) => {
    const provider = providerById.get(group.label)
    const { providerLabel, unavailable, configured, catalogIsUsable } =
      providerGroupState(group, provider)
    const set = configured || catalogIsUsable
    return (
      <section
        key={group.label}
        aria-label={providerLabel}
        data-provider-group={group.label}
        className="pb-1"
      >
        {/* The group label: the provider's mark and its own name (`Anthropic`,
            `Claude Code`), so the same model family under two credentials
            reads as two. */}
        {set || !onConfigureProvider ? (
          <ProviderHead
            size="touch"
            providerId={group.label}
            providerLabel={providerLabel}
            provider={provider}
            account={accountOf(accounts, group.label)}
            onConfigure={
              onConfigureProvider && (() => onConfigureProvider(group.label))
            }
          />
        ) : null}
        {group.label === 'xai' ? renderNotice(group.label) : null}
        {!set && onConfigureProvider ? (
          renderConfigureRow(group.label, providerLabel)
        ) : catalogIsUsable ? (
          group.options.map((option) =>
            renderModelRow(option, { key: option.id, id: option.id }, 'group'),
          )
        ) : group.label === 'xai' && provider?.discovery ? null : (
          <p className="px-3 pb-2 text-sm text-ink-faint">
            {noModelsReason(group.label, provider, { unavailable, configured })}
          </p>
        )}
      </section>
    )
  }

  // Nothing to list, nothing to search: the one thing to do is add a provider.
  const empty =
    !loading &&
    !searching &&
    groups.length === 0 &&
    !automaticRow &&
    !unavailableValue

  return (
    <div
      className={cn(
        'flex min-h-0 flex-1 flex-col font-inter text-base text-ink',
        className,
      )}
    >
      {empty ? null : (
        // Add a provider sits beside the search, always in view: at the foot
        // of a long catalog it was a scroll away and easy to miss on a phone.
        <div className="flex shrink-0 items-center gap-2 px-4 pb-1.5">
          <SearchField
            value={filter}
            onChange={(next) => {
              if (!searching && filterWordsOf(next).length > 0) {
                setHeldHeight(
                  Math.max(
                    listRef.current?.offsetHeight ?? 0,
                    PANEL_MIN_SEARCH_HEIGHT,
                  ),
                )
              }
              setFilter(next)
              setActiveIndex(next === '' ? null : 0)
            }}
            onKeyDown={onFilterKeyDown}
            autoFocus={autoFocusFilter}
            touch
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
            className="flex-1"
          />
          {onAddProvider ? (
            <Button
              type="button"
              variant="secondary"
              size="touch"
              aria-label="Add a provider"
              disabled={disabled}
              onClick={onAddProvider}
            >
              <Plus aria-hidden data-icon="inline-start" />
              Provider
            </Button>
          ) : null}
        </div>
      )}
      <div
        id="model-picker-list"
        ref={listRef}
        className={cn(
          'relative flex min-h-0 flex-1 flex-col overflow-y-auto overscroll-contain px-2 pt-0.5 pb-2',
          searching &&
            heldHeight !== null &&
            'flex-[0_1_auto] h-(--held-list-height)',
          contentClassName,
        )}
        style={
          searching && heldHeight !== null
            ? ({ '--held-list-height': `${heldHeight}px` } as CSSProperties)
            : undefined
        }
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
              PANEL_ROW,
              automaticSelected
                ? 'bg-surface-selected hover:bg-surface-active'
                : activeKey === AUTOMATIC_ROW && 'bg-surface-hover',
              'shrink-0',
            )}
          >
            <span className="min-w-0 flex-1 truncate">
              {automaticRow.label}
            </span>
            {automaticSelected ? (
              <Check className="size-4.5 shrink-0 text-ink" aria-hidden />
            ) : null}
          </Pressable>
        ) : null}
        {unavailableValue && !searching
          ? renderUnavailable(unavailableValue)
          : null}
        {loading ? (
          <ModelsLoading />
        ) : empty ? (
          <NoProviders onAddProvider={onAddProvider} disabled={disabled} />
        ) : searching ? (
          searchRows.length > 0 ? (
            searchRows.map((row) =>
              row.kind === 'model'
                ? renderModelRow(
                    row.option,
                    { key: row.option.id, id: row.option.id },
                    'search',
                  )
                : row.kind === 'notice'
                  ? renderNotice(row.providerId, true)
                  : onConfigureProvider
                    ? renderConfigureRow(
                        row.providerId,
                        providerDisplayName(
                          providerById.get(row.providerId),
                          row.providerId,
                        ),
                      )
                    : null,
            )
          ) : automaticRow ? null : (
            <NoModelMatches query={filter.trim()} />
          )
        ) : (
          <>
            {favorites.length > 0 ? (
              <section aria-label="Favorites" data-model-favorites>
                <div className="flex min-h-11 items-center justify-between px-3">
                  <h3 className="text-sm font-normal text-ink-faint">
                    Favorites
                  </h3>
                  {onManage ? (
                    <Button
                      type="button"
                      variant="ghost"
                      size="touch"
                      aria-label="Manage favorites"
                      disabled={disabled}
                      onClick={onManage}
                      className="-mr-4"
                    >
                      Manage
                    </Button>
                  ) : null}
                </div>
                <div className="flex flex-col gap-0.5">
                  {favorites.map((row) => {
                    const option = optionsById.get(row.id)
                    return option
                      ? renderModelRow(option, row, 'favorite')
                      : null
                  })}
                </div>
              </section>
            ) : null}
            {favorites.length > 0 && groups.length > 0 ? (
              <h3 className="mx-1 mt-2 flex min-h-11 shrink-0 items-center border-t border-edge px-2 text-sm font-normal text-ink-faint">
                All models
              </h3>
            ) : null}
            {groups.map(renderGroup)}
          </>
        )}
      </div>

      {showReasoningEffort ? (
        <ModelFoot
          hasModel={selected !== undefined}
          efforts={selectedEfforts}
          thinkingLevel={thinkingLevel}
          onThinkingLevelChange={onThinkingLevelChange}
          speeds={speedOptionsFor(selected)}
          speed={effectiveSpeed(selected, speed)}
          onSpeedChange={onSpeedChange}
          disabled={disabled || loading}
          className="px-4 pt-3.5 pb-1"
        />
      ) : null}
    </div>
  )
}
