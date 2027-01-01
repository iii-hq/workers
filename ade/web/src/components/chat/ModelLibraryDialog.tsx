import { ArrowLeft, GripVertical, Pin, Plus, X } from '@iii-workers/icons'
import { motion, useReducedMotion } from 'motion/react'
import {
  type DragEvent,
  type ReactNode,
  type RefObject,
  useEffect,
  useRef,
  useState,
} from 'react'
import { Badge } from '@/components/shadcn/badge'
import { Button } from '@/components/shadcn/button'
import { Dialog, DialogClose, DialogTitle } from '@/components/shadcn/dialog'
import {
  FormDialogDescription,
  FormDialogTitle,
  PanelDialogContent,
} from '@/components/ui/FormDialog'
import { IconButton } from '@/components/ui/IconButton'
import { PhoneHeader } from '@/components/ui/PhoneHeader'
import { Pressable } from '@/components/ui/Pressable'
import { SearchField } from '@/components/ui/SearchField'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { useModelAccounts } from '@/hooks/use-provider-accounts-value'
import { useVisualViewportFit } from '@/hooks/use-visual-viewport-fit'
import {
  discoveryBlocksModels,
  type ProviderListEntry,
} from '@/lib/models-catalog'
import {
  isPinned,
  PINNED_MODELS_MAX,
  type PinnedModel,
  pinModel,
  unpinModel,
} from '@/lib/pinned-models'
import { accountOf } from '@/lib/provider-accounts'
import { cn } from '@/lib/utils'
import { useUnsavedGuard } from '@/pages/Configuration/tabs/WorkersTab/useUnsavedGuard'
import type { ModelId, ModelOption, ThinkingLevel } from '@/types/chat'
import {
  AddProviderPanel,
  type AddProviderPanelProps,
} from './AddProviderPanel'
import { ModelIdentityMeta } from './ModelIdentity'
import { ModelMark } from './ModelMark'
import { NoModelMatches, ProviderHead } from './ModelRows'
import {
  formatEffortLabel,
  formatModelLabel,
  providerForModel,
  providerName,
} from './model-picker-presentation'
import { ProviderConfigurationPanel } from './ProviderConfigurationPanel'
import { ProviderIcon } from './ProviderIcon'

const DRAG_MIME = 'application/x-iii-model'

export type LibraryView =
  | { kind: 'library' }
  | { kind: 'provider'; id: string }
  | { kind: 'add-provider' }

interface ModelLibraryDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  value: ModelId | null
  options: ModelOption[]
  providers: ProviderListEntry[]
  pinned: PinnedModel[]
  thinkingLevel: ThinkingLevel
  onPinnedChange: (next: PinnedModel[]) => void
  disabled?: boolean
  /** The page the dialog opens on (⌘K opens a provider's settings directly). */
  initialView?: LibraryView
  /** The search the library opens with (⌘K hands over what was typed). */
  initialQuery?: string
  registryWorkers?: AddProviderPanelProps['registryWorkers']
}

interface ProviderColumn {
  id: string
  label: string
  provider: ProviderListEntry | undefined
  options: ModelOption[]
  /** The catalog can be picked from; otherwise the column offers setup. */
  usable: boolean
  unavailable: boolean
}

function providerColumns(
  options: ModelOption[],
  providers: ProviderListEntry[],
): ProviderColumn[] {
  const byProvider = new Map<string, ModelOption[]>()
  for (const option of options) {
    const id = providerForModel(option.id) ?? '—'
    byProvider.set(id, [...(byProvider.get(id) ?? []), option])
  }
  const providerById = new Map(providers.map((p) => [p.id, p]))
  const ids = new Set([...byProvider.keys(), ...providers.map((p) => p.id)])
  return [...ids]
    .sort((a, b) => a.localeCompare(b))
    .map((id) => {
      const provider = providerById.get(id)
      const models = byProvider.get(id) ?? []
      const configured = provider?.configured ?? models.length > 0
      const ownsAuthentication =
        provider !== undefined && provider.credential_env_var === undefined
      return {
        id,
        label: providerName(id, provider?.display_name) ?? id,
        provider,
        options: models,
        usable: models.length > 0 && (configured || ownsAuthentication),
        unavailable:
          provider?.available === false || discoveryBlocksModels(provider),
      }
    })
}

/** Mounted inside the popup, so its ref is set when the hook reads it. */
function FitToViewport({ popup }: { popup: RefObject<HTMLElement | null> }) {
  useVisualViewportFit(popup)
  return null
}

/**
 * The library behind the quick menu's All models: the five pinned slots
 * across the top (the first is the default; putting a model there makes the
 * next chat start on it, then new chats follow the last chat's model; they stay
 * stuck to the top while the catalog scrolls, so every drag ends on screen),
 * every provider's catalog in columns below. Drag a model onto a slot to pin it there, drag
 * a slot onto another to reorder, drag a slot down into the library (or
 * click its X) to unpin; a click on a library row pins or unpins it too.
 * A provider that still needs setup offers its configuration in place.
 *
 * On a phone it is a screen of its own: the pins are a short list with an X
 * each, a tap on a model pins or unpins it (touch has no drag), and a
 * provider's settings or the add page take the screen's place.
 */
export function ModelLibraryDialog({
  open,
  onOpenChange,
  value,
  options,
  providers,
  pinned,
  thinkingLevel,
  onPinnedChange,
  disabled,
  initialView,
  initialQuery,
  registryWorkers,
}: ModelLibraryDialogProps) {
  const [view, setView] = useState<LibraryView>({ kind: 'library' })
  const [dragId, setDragId] = useState<ModelId | null>(null)
  const [overSlot, setOverSlot] = useState<number | null>(null)
  const [query, setQuery] = useState('')
  // Clearing a query unmounts its panel. Keep a deliberate lookup until close.
  const [manualRows, setManualRows] =
    useState<AddProviderPanelProps['registryWorkers']>()
  useEffect(() => {
    if (!open) setManualRows(undefined)
  }, [open])
  const discovery = {
    registryWorkers: manualRows ?? registryWorkers,
    onManualResult: setManualRows,
  }
  // Registry providers matching the search (`null` while it loads), so
  // "No match" waits for them.
  const [registryMatches, setRegistryMatches] = useState<number | null>(null)
  // An add waiting (up to 5 s) to open the new provider's settings holds the
  // dialog's other controls until it opens or the wait runs out.
  const [addBusy, setAddBusy] = useState(false)
  // Each opening starts where it was asked to: the library, a provider's
  // settings or the add page, with any search already typed.
  useEffect(() => {
    if (!open) return
    setView(initialView ?? { kind: 'library' })
    setQuery(initialQuery ?? '')
  }, [open, initialView, initialQuery])
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const popupRef = useRef<HTMLDivElement>(null)
  const reduceMotion = useReducedMotion() ?? false
  const guard = useUnsavedGuard()

  // A drag ends somewhere this dialog may not hear about: outside the
  // window, on a slot whose source card just unmounted (it was unpinned by
  // the drop), with Escape. The window hears all of them, so the
  // highlight and the faded source never outlive the drag.
  useEffect(() => {
    if (!open) return
    const reset = () => {
      setDragId(null)
      setOverSlot(null)
    }
    window.addEventListener('dragend', reset)
    window.addEventListener('drop', reset)
    return () => {
      window.removeEventListener('dragend', reset)
      window.removeEventListener('drop', reset)
    }
  }, [open])
  const optionsById = new Map(options.map((option) => [option.id, option]))
  const providerById = new Map(providers.map((p) => [p.id, p]))
  const accounts = useModelAccounts(providers)
  // Search: every word must appear in the model's name, its id or its
  // provider's name, so "opus 4" or "copilot gpt" narrows across providers.
  // A provider with nothing matching drops out of the columns.
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean)
  const searching = words.length > 0
  const matches = (haystack: string) =>
    words.every((word) => haystack.toLowerCase().includes(word))
  const columns = providerColumns(options, providers).flatMap((column) => {
    if (!searching) return [column]
    if (!column.usable) return matches(column.label) ? [column] : []
    const found = column.options.filter((option) =>
      matches(`${formatModelLabel(option.label)} ${option.id} ${column.label}`),
    )
    return found.length > 0 ? [{ ...column, options: found }] : []
  })

  const openProvider = (id: string) => setView({ kind: 'provider', id })

  /** A library row: the model, pinned or not; in a search (`identity`) it
   *  also names its provider, how it is paid for and the account, since the
   *  results sit under no provider heading. */
  const renderLibraryRow = (
    option: ModelOption,
    column: ProviderColumn,
    identity: boolean,
  ) => {
    const pinnedHere = isPinned(pinned, option.id)
    const label = formatModelLabel(option.label)
    const canPin = !disabled && !column.unavailable
    const meta = identity ? (
      <ModelIdentityMeta
        providerId={column.id}
        providerLabel={column.label}
        provider={column.provider}
        account={accountOf(accounts, column.id)}
        className="text-body"
      />
    ) : null
    const mark = (
      <ModelMark
        modelId={option.id}
        modelLabel={option.label}
        providerIconSvg={column.provider?.icon_svg}
        providerLabel={column.label}
        providerId={column.id}
        className="size-4.5 shrink-0"
      />
    )
    return (
      <li
        key={option.id}
        draggable={canPin && !phone}
        onDragStart={(event) => onDragStart(event, option.id)}
        onDragEnd={onDragEnd}
        className={cn(
          'group/row flex items-center',
          !phone && 'h-9.5 gap-2 border-b border-edge pr-0.5',
          !phone && canPin && 'cursor-grab active:cursor-grabbing',
          dragId === option.id && 'opacity-50',
          column.unavailable && 'opacity-50',
        )}
      >
        <Pressable
          data-model-option={option.id}
          disabled={!canPin}
          aria-pressed={pinnedHere}
          title={
            pinnedHere
              ? `Unpin ${label}`
              : full
                ? `Pin ${label} in place of the last pin`
                : `Pin ${label}`
          }
          onClick={() => togglePin(option.id)}
          className={cn(
            'flex min-w-0 flex-1 items-center text-left text-ink hover:bg-surface-hover active:bg-surface-active disabled:cursor-default',
            phone
              ? 'min-h-11.5 gap-2.5 rounded-md px-3 text-base'
              : 'h-full gap-2 px-0.5 text-sm',
            phone && identity && 'min-h-14 gap-3 py-1.5',
          )}
        >
          {phone || identity ? mark : null}
          {phone && identity ? (
            <span className="flex min-w-0 flex-1 flex-col gap-0.5">
              <span className="truncate">{label}</span>
              {meta}
            </span>
          ) : (
            <>
              <span className="min-w-0 truncate">{label}</span>
              {meta}
            </>
          )}
          <Pin
            aria-hidden
            className={cn(
              'ml-auto shrink-0',
              phone ? 'size-4.5' : 'size-4',
              pinnedHere
                ? 'text-ink'
                : phone
                  ? 'text-ink-ghost'
                  : 'text-ink-ghost opacity-0 group-hover/row:opacity-100',
            )}
          />
        </Pressable>
        {phone ? null : (
          <GripVertical
            className="size-4 shrink-0 text-ink-ghost"
            aria-hidden
          />
        )}
      </li>
    )
  }

  /** A provider with nothing to pin from yet: the way to its settings. */
  const renderSetup = (column: ProviderColumn) => (
    <Pressable
      disabled={disabled}
      data-configure-provider={column.id}
      onClick={() => openProvider(column.id)}
      className={cn(
        'flex w-full items-center justify-center gap-2 rounded-md border border-dashed border-input px-3 font-medium text-ink hover:bg-surface-hover',
        phone ? 'h-control-touch text-base' : 'h-9.5 text-sm',
      )}
    >
      {searching ? (
        <ProviderIcon
          iconSvg={column.provider?.icon_svg}
          label={column.label}
          providerId={column.id}
        />
      ) : null}
      <span className="min-w-0 truncate">
        {column.unavailable
          ? `${column.label} not loaded`
          : `Configure ${column.label}`}
      </span>
    </Pressable>
  )

  const effortFor = (id: ModelId): ThinkingLevel =>
    pinned.find((entry) => entry.id === id)?.effort ??
    (id === value ? thinkingLevel : 'default')

  const handleOpenChange = (next: boolean) => {
    if (next) {
      onOpenChange(true)
      return
    }
    guard.tryNavigate(() => {
      setView({ kind: 'library' })
      setDragId(null)
      setQuery('')
      onOpenChange(false)
    })
  }

  const onDragStart = (event: DragEvent, id: ModelId) => {
    event.dataTransfer.setData(DRAG_MIME, id)
    event.dataTransfer.setData('text/plain', id)
    event.dataTransfer.effectAllowed = 'move'
    setDragId(id)
  }
  const onDragEnd = () => {
    setDragId(null)
    setOverSlot(null)
  }
  const draggedId = (event: DragEvent): ModelId | null =>
    event.dataTransfer.getData(DRAG_MIME) || dragId
  const dropOnSlot = (event: DragEvent, index: number) => {
    event.preventDefault()
    const id = draggedId(event)
    setOverSlot(null)
    setDragId(null)
    if (!id || !optionsById.has(id)) return
    onPinnedChange(pinModel(pinned, { id, effort: effortFor(id) }, index))
  }
  const dropOnLibrary = (event: DragEvent) => {
    const id = draggedId(event)
    setDragId(null)
    setOverSlot(null)
    if (!id || !isPinned(pinned, id)) return
    event.preventDefault()
    onPinnedChange(unpinModel(pinned, id))
  }
  const togglePin = (id: ModelId) => {
    if (disabled) return
    onPinnedChange(
      isPinned(pinned, id)
        ? unpinModel(pinned, id)
        : pinModel(pinned, { id, effort: effortFor(id) }),
    )
  }

  const slots: Array<PinnedModel | null> = Array.from(
    { length: PINNED_MODELS_MAX },
    (_, index) => pinned[index] ?? null,
  )
  const full = pinned.length >= PINNED_MODELS_MAX

  const unpin = (id: ModelId) => onPinnedChange(unpinModel(pinned, id))
  const slotModel = (slot: PinnedModel) => {
    const option = optionsById.get(slot.id)
    const providerId = providerForModel(slot.id)
    const provider = providerId ? providerById.get(providerId) : undefined
    return {
      option,
      providerId,
      provider,
      providerLabel: providerName(providerId, provider?.display_name) ?? '',
    }
  }

  /** Touch: the pins are a list, a thumb's X at the end of each. */
  const pinnedList = pinned.some((slot) => optionsById.has(slot.id)) ? (
    <ul
      aria-label="pinned models"
      data-pinned-slots
      className="mx-4 mt-1.5 mb-2 divide-y divide-edge rounded-xl border border-edge bg-card"
    >
      {pinned.map((slot, index) => {
        const { option, provider, providerId, providerLabel } = slotModel(slot)
        if (!option) return null
        const label = formatModelLabel(option.label)
        return (
          <li
            key={slot.id}
            data-pinned-slot={index}
            className="flex min-h-12 items-center gap-2.5 pr-0.5 pl-3.5"
          >
            <ModelMark
              modelId={option.id}
              modelLabel={option.label}
              providerIconSvg={provider?.icon_svg}
              providerLabel={providerLabel}
              providerId={providerId}
              className="size-4.5 shrink-0"
            />
            <span className="min-w-0 flex-1 truncate text-base text-ink">
              {label}
            </span>
            {slot.effort === 'default' ? null : (
              <span className="shrink-0 text-sm text-ink-faint">
                {formatEffortLabel(slot.effort)}
              </span>
            )}
            {index === 0 ? <Badge variant="secondary">Default</Badge> : null}
            <IconButton
              label={`Unpin ${label}`}
              tooltip={false}
              size="touch"
              disabled={disabled}
              onClick={() => unpin(slot.id)}
            >
              <X className="size-4.5" aria-hidden />
            </IconButton>
          </li>
        )
      })}
    </ul>
  ) : null

  /* The slots stay put while the catalog scrolls under them: a model found
     far down a long column is still one drag up to a slot that is on screen.
     The sticky block wears the dialog's own surface, full-bleed, so the rows
     pass behind it. */
  const pinnedCards = (
    <div
      data-pinned-slots
      className="sticky top-0 z-10 border-b border-edge bg-dialog-surface px-6 pt-4 pb-4.5"
    >
      <ul
        aria-label="pinned models"
        className="grid grid-cols-3 gap-3 @3xl:grid-cols-5"
      >
        {slots.map((slot, index) => {
          const { option, provider, providerId, providerLabel } = slot
            ? slotModel(slot)
            : {
                option: undefined,
                provider: undefined,
                providerId: null,
                providerLabel: '',
              }
          const over = overSlot === index
          return (
            <li
              key={slot?.id ?? `empty-${index}`}
              data-pinned-slot={index}
              draggable={Boolean(slot) && !disabled}
              onDragStart={
                slot ? (event) => onDragStart(event, slot.id) : undefined
              }
              onDragEnd={onDragEnd}
              onDragOver={(event) => {
                event.preventDefault()
                event.dataTransfer.dropEffect = 'move'
                if (overSlot !== index) setOverSlot(index)
              }}
              onDragLeave={(event) => {
                // Leaving for a child of the slot is not leaving.
                const next = event.relatedTarget as Node | null
                if (next && event.currentTarget.contains(next)) return
                if (overSlot === index) setOverSlot(null)
              }}
              onDrop={(event) => dropOnSlot(event, index)}
              className="relative h-32"
            >
              {/* The card is what moves: a pin that changes slot slides to
                  its new place. */}
              <motion.div
                layoutId={slot ? `pinned-${slot.id}` : undefined}
                layout={slot && !reduceMotion ? 'position' : undefined}
                initial={false}
                transition={{
                  layout: reduceMotion
                    ? { duration: 0 }
                    : { duration: 0.2, ease: [0.2, 0, 0, 1] },
                }}
                className={cn(
                  'absolute inset-0 flex flex-col items-center justify-center gap-1 rounded-xl border p-3 text-center transition-colors',
                  slot
                    ? 'cursor-grab border-edge bg-background active:cursor-grabbing'
                    : 'border-dashed border-input',
                  over && 'bg-surface-hover ring-3 ring-ring/50',
                  slot && dragId === slot.id && 'opacity-50',
                )}
              >
                {index === 0 ? (
                  <span className="absolute top-2.5 left-2.5 flex">
                    <Badge variant="secondary">Default</Badge>
                  </span>
                ) : null}
                {slot && option ? (
                  <>
                    <ModelMark
                      modelId={option.id}
                      modelLabel={option.label}
                      providerIconSvg={provider?.icon_svg}
                      providerLabel={providerLabel}
                      providerId={providerId}
                      className="mb-1 size-6.5 shrink-0"
                    />
                    <span className="max-w-full shrink-0 truncate text-sm font-medium text-ink">
                      {formatModelLabel(option.label)}
                    </span>
                    <span className="text-body text-ink-faint">
                      {slot.effort === 'default'
                        ? 'Model default'
                        : formatEffortLabel(slot.effort)}
                    </span>
                    <ModelIdentityMeta
                      providerId={providerId}
                      providerLabel={providerLabel}
                      provider={provider}
                      account={accountOf(accounts, providerId)}
                      className="max-w-full text-body"
                    />
                    {disabled ? null : (
                      <span className="absolute top-1 right-1 flex">
                        <IconButton
                          label={`Unpin ${formatModelLabel(option.label)}`}
                          onClick={() => unpin(slot.id)}
                        >
                          <X className="size-4" aria-hidden />
                        </IconButton>
                      </span>
                    )}
                  </>
                ) : (
                  <span className="text-sm text-ink-faint">
                    Drop a model here
                  </span>
                )}
              </motion.div>
            </li>
          )
        })}
      </ul>
    </div>
  )

  const searchBar = (
    <>
      <SearchField
        value={query}
        onChange={setQuery}
        touch={phone}
        placeholder="Search models"
        // Read-only while an add waits to open its settings, so the result
        // being added cannot be filtered away.
        readOnly={addBusy}
        aria-label="search models"
        autoCapitalize="none"
        autoCorrect="off"
        autoComplete="off"
        spellCheck={false}
        className={phone ? 'flex-1' : 'w-56'}
      />
      <Button
        type="button"
        variant="secondary"
        size={phone ? 'touch' : 'lg'}
        aria-label="Add a provider"
        disabled={disabled || addBusy}
        onClick={() => setView({ kind: 'add-provider' })}
      >
        <Plus aria-hidden data-icon="inline-start" />
        {phone ? 'Provider' : 'Add provider'}
      </Button>
    </>
  )

  const catalog = (
    <section
      aria-label="model catalog"
      onDragOver={(event) => {
        if (dragId && isPinned(pinned, dragId)) event.preventDefault()
      }}
      onDrop={dropOnLibrary}
      className={cn(
        phone
          ? 'flex flex-col px-1 pb-6'
          : 'grid gap-x-6 gap-y-4 px-6 pt-4 pb-6 [grid-template-columns:repeat(auto-fill,minmax(15rem,1fr))]',
      )}
    >
      {searching && columns.length > 0 ? (
        // A search is one list, no provider headings: each row names its
        // provider; one needing setup is one row.
        <section
          aria-label="matching models"
          data-library-search
          className="col-span-full min-w-0"
        >
          <ul className="flex flex-col">
            {columns.flatMap((column) =>
              column.usable
                ? column.options.map((option) =>
                    renderLibraryRow(option, column, true),
                  )
                : [
                    <li
                      key={`configure:${column.id}`}
                      className={phone ? 'px-3 py-1.5' : 'py-1.5'}
                    >
                      {renderSetup(column)}
                    </li>,
                  ],
            )}
          </ul>
        </section>
      ) : null}
      {(searching ? [] : columns).map((column) => (
        <section
          key={column.id}
          aria-label={column.label}
          data-provider-group={column.id}
          className="min-w-0"
        >
          <ProviderHead
            providerId={column.id}
            providerLabel={column.label}
            provider={column.provider}
            account={accountOf(accounts, column.id)}
            size={phone ? 'touch' : 'column'}
            noted={!column.usable}
            onConfigure={
              column.usable ? () => openProvider(column.id) : undefined
            }
          />
          {column.usable ? (
            <ul className="flex flex-col">
              {column.options.map((option) =>
                renderLibraryRow(option, column, false),
              )}
            </ul>
          ) : (
            <div className={phone ? 'px-3 pb-2' : undefined}>
              {renderSetup(column)}
            </div>
          )}
        </section>
      ))}
      {searching ? (
        <AddProviderPanel
          query={query}
          {...discovery}
          providers={providers}
          onMatchCount={setRegistryMatches}
          onBusyChange={setAddBusy}
          disabled={disabled}
          onConfigureProvider={openProvider}
        />
      ) : null}
      {searching && columns.length === 0 && registryMatches === 0 ? (
        <div className="col-span-full flex">
          <NoModelMatches query={query.trim()} what="model or provider" />
        </div>
      ) : null}
    </section>
  )

  const close = () => handleOpenChange(false)
  const library = phone ? (
    <>
      <PhoneHeader title="Models" backLabel="Close models" onBack={close} />
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain">
        <p className="px-4 pt-3 pb-2.5 text-sm text-pretty text-ink-faint">
          Pin up to five models for the quick menu. Tap a model to pin or unpin
          it.
        </p>
        {/* The search stays in reach down a long catalog. */}
        <div className="sticky top-0 z-10 flex items-center gap-2 bg-background px-4 pt-0.5 pb-1.5">
          {searchBar}
        </div>
        {searching ? null : pinnedList}
        {catalog}
      </div>
    </>
  ) : (
    <>
      <div className="flex shrink-0 flex-wrap items-start gap-x-6 gap-y-3 px-6 pt-5">
        <div className="min-w-64 max-w-xl flex-1">
          <DialogTitle className="text-lg font-semibold">Models</DialogTitle>
          <FormDialogDescription>
            Pin up to five models for the quick menu. Drag to arrange them. A
            new chat starts on your last chat&apos;s model, or the first one
            here.
          </FormDialogDescription>
        </div>
        <div className="ml-auto flex shrink-0 items-center gap-2">
          {searchBar}
          <CloseButton />
        </div>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto">
        {pinnedCards}
        {catalog}
      </div>
    </>
  )

  const back = () => guard.tryNavigate(() => setView({ kind: 'library' }))
  const shown = view.kind === 'provider' ? providerById.get(view.id) : undefined
  const pageTitle =
    view.kind === 'provider'
      ? (providerName(view.id, shown?.display_name) ?? view.id)
      : 'Add a provider'
  const pageAbout =
    view.kind === 'provider'
      ? 'Credentials and provider-specific settings.'
      : 'Provider workers from the workers registry.'
  const pageMark =
    view.kind === 'provider' ? (
      <ProviderIcon
        iconSvg={shown?.icon_svg}
        label={pageTitle}
        providerId={view.id}
        className="size-5.5"
      />
    ) : null
  const pageHead: ReactNode = phone ? (
    <PhoneHeader
      title={pageTitle}
      subtitle={pageAbout}
      leading={pageMark}
      backLabel="back to models"
      // An add that is about to open the new provider's settings holds the
      // page until it does.
      onBack={addBusy ? () => undefined : back}
    />
  ) : (
    <div className="flex shrink-0 items-center gap-3 border-b border-edge py-3 pr-4 pl-4">
      <IconButton
        label="back to models"
        tooltip="Back to models"
        size="lg"
        disabled={addBusy}
        onClick={back}
      >
        <ArrowLeft className="size-4" aria-hidden />
      </IconButton>
      {pageMark}
      <div className="min-w-0 flex-1">
        <FormDialogTitle>{pageTitle}</FormDialogTitle>
        <FormDialogDescription>{pageAbout}</FormDialogDescription>
      </div>
      <CloseButton />
    </div>
  )

  return (
    <Dialog open={open} onOpenChange={handleOpenChange}>
      <PanelDialogContent
        ref={popupRef}
        aria-label="model library"
        variant={phone ? 'screen' : 'default'}
        showCloseButton={false}
        // A phone's keyboard waits for a tap on the search.
        initialFocus={phone ? popupRef : undefined}
        // A fixed height for the library, not a cap: the dialog is centred,
        // so a box that shrank as the search narrowed the list moved the
        // search field away from the caret on every keystroke. A provider's
        // settings read best as one comfortable column, as tall as they are.
        className={cn(
          '@container flex flex-col overflow-hidden',
          phone
            ? 'bg-background'
            : view.kind === 'library'
              ? 'h-[min(82dvh,58rem)] [--dialog-max-width:min(75rem,calc(100vw-2rem))]'
              : 'max-h-[min(82dvh,58rem)] min-h-80 [--dialog-max-width:min(44rem,calc(100vw-2rem))]',
        )}
      >
        {phone ? <FitToViewport popup={popupRef} /> : null}
        {view.kind === 'library' ? (
          library
        ) : (
          <>
            {pageHead}
            {view.kind === 'provider' ? (
              <ProviderConfigurationPanel
                providerId={view.id}
                onDirtyChange={guard.setDirty}
              />
            ) : (
              <AddProviderPanel
                {...discovery}
                disabled={disabled}
                onBusyChange={setAddBusy}
                onConfigureProvider={openProvider}
              />
            )}
          </>
        )}
      </PanelDialogContent>
    </Dialog>
  )
}

function CloseButton() {
  return (
    <DialogClose render={<IconButton label="Close" size="lg" />}>
      <X aria-hidden className="size-4.5" />
    </DialogClose>
  )
}
