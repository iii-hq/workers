import {
  ArrowLeft,
  GripVertical,
  Plus,
  Search,
  Star,
  X,
} from '@iii-workers/icons'
import { motion, useReducedMotion } from 'motion/react'
import {
  type CSSProperties,
  type DragEvent,
  type UIEvent,
  useEffect,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { eyebrowClassName } from '@/components/ui/Eyebrow'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { useModelAccounts } from '@/hooks/use-provider-accounts-value'
import {
  discoveryBlocksModels,
  type ProviderListEntry,
} from '@/lib/models-catalog'
import { isPinned, type PinnedModel, pinModel } from '@/lib/pinned-models'
import { accountOf } from '@/lib/provider-accounts'
import { connectionKindOf } from '@/lib/provider-connection'
import { bundledProviderMark } from '@/lib/provider-marks'
import { cn } from '@/lib/utils'
import { useUnsavedGuard } from '@/pages/Configuration/tabs/WorkersTab/useUnsavedGuard'
import type { ModelId, ModelOption, ThinkingLevel } from '@/types/chat'
import { AddProviderPanel } from './AddProviderPanel'
import { AccountTag, ConnectionIcon, ModelIdentityMeta } from './ModelIdentity'
import { ModelMark } from './ModelMark'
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
  /** The favorites in a new order, or with a model dropped among them. */
  onPinnedChange: (next: PinnedModel[]) => void
  /** Star a model, or take its star away. */
  onToggleFavorite: (id: ModelId, effort: ThinkingLevel) => void
  /** The first favorite is what a new chat starts on (iii's are). */
  startsNewChats?: boolean
  disabled?: boolean
  /** The page the dialog opens on (⌘K opens a provider's settings directly). */
  initialView?: LibraryView
  /** The search the library opens with (⌘K hands over what was typed). */
  initialQuery?: string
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

/**
 * The library behind the quick menu's Manage models: the favorites across
 * the top (the first is the default; putting a model there makes the next
 * chat start on it, then new chats follow the last chat's model; they stay
 * stuck to the top while the catalog scrolls, so every drag ends on screen),
 * every provider's catalog in columns below. Drag a model onto a favorite to
 * star it there, drag a favorite onto another to reorder, drag one down into
 * the library (or click its X) to take its star; a click on a library row
 * stars or unstars it too.
 * A provider that still needs setup offers its configuration in place.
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
  onToggleFavorite,
  startsNewChats = false,
  disabled,
  initialView,
  initialQuery,
}: ModelLibraryDialogProps) {
  const [view, setView] = useState<LibraryView>({ kind: 'library' })
  const [dragId, setDragId] = useState<ModelId | null>(null)
  const [overSlot, setOverSlot] = useState<number | null>(null)
  const [query, setQuery] = useState('')
  // Registry providers matching the search (`null` while it loads), so
  // "No match" waits for them.
  const [registryMatches, setRegistryMatches] = useState<number | null>(null)
  // An add waiting (up to 5 s) to open the new provider's settings holds the
  // dialog's other controls until it opens or the wait runs out.
  const [addBusy, setAddBusy] = useState(false)
  const searchRef = useRef<HTMLInputElement>(null)
  // Each opening starts where it was asked to: the library, a provider's
  // settings or the add page, with any search already typed.
  useEffect(() => {
    if (!open) return
    setView(initialView ?? { kind: 'library' })
    setQuery(initialQuery ?? '')
  }, [open, initialView, initialQuery])
  // The catalog has scrolled under the sticky slots: a hairline then marks
  // the slots' edge so the rows visibly slide beneath it.
  const [scrolled, setScrolled] = useState(false)
  const onCatalogScroll = (event: UIEvent<HTMLDivElement>) => {
    const next = event.currentTarget.scrollTop > 0
    setScrolled((prev) => (prev === next ? prev : next))
  }
  const reduceMotion = useReducedMotion() ?? false
  const guard = useUnsavedGuard()
  const favoritesRef = useRef<HTMLUListElement>(null)

  // A drag ends somewhere this dialog may not hear about: outside the
  // window, on a slot whose source card just unmounted (it lost its star by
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
    return (
      <li
        key={option.id}
        draggable={canPin}
        onDragStart={(event) => onDragStart(event, option.id)}
        onDragEnd={onDragEnd}
        className={cn(
          'flex h-11 items-center gap-2 rounded-md bg-panel-raised pr-1.5 pl-3 ring-1 ring-border dark:ring-edge',
          canPin && 'cursor-grab active:cursor-grabbing',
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
              ? `Remove ${label} from favorites`
              : `Add ${label} to favorites`
          }
          onClick={() => togglePin(option.id)}
          className="flex h-full min-w-0 flex-1 items-center gap-2 text-left text-sm text-ink disabled:cursor-default"
        >
          <span className="min-w-0 truncate">{label}</span>
          {identity ? (
            <ModelIdentityMeta
              providerId={column.id}
              providerLabel={column.label}
              provider={column.provider}
              account={accountOf(accounts, column.id)}
              className="mr-auto"
            />
          ) : null}
          <Star
            className={cn(
              'ml-auto size-4 shrink-0',
              pinnedHere ? 'text-warn' : 'text-ink-ghost',
            )}
            aria-hidden
          />
        </Pressable>
        <GripVertical
          className="size-4 shrink-0 text-ink-ghost @max-md:hidden"
          aria-hidden
        />
      </li>
    )
  }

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
    onToggleFavorite(id, effortFor(id))
  }
  const togglePin = (id: ModelId) => {
    if (disabled) return
    onToggleFavorite(id, effortFor(id))
  }

  // One card per favorite, then an empty one to drop the next model on.
  const slots: Array<PinnedModel | null> = [...pinned, null]

  return (
    <Dialog open={open} onOpenChange={handleOpenChange}>
      <DialogContent
        aria-label="model library"
        style={
          {
            // The library spreads out; a provider's settings read best as
            // one comfortable column.
            '--dialog-max-width': view.kind === 'library' ? '76rem' : '44rem',
          } as CSSProperties
        }
        // A fixed height, not a cap: the dialog is centred, so a box that
        // shrank as the search narrowed the list moved the search field
        // away from the caret on every keystroke.
        className="@container flex h-[min(88dvh,900px)] flex-col gap-0 overflow-hidden p-0"
      >
        {view.kind === 'library' ? (
          <>
            {/* Title leads, the dialog's two controls trail on the same row
 (pr-14 clears the close button); in a narrow dialog they
 wrap under the description instead of squeezing it. */}
            <div className="flex shrink-0 flex-wrap items-start gap-x-6 gap-y-3 px-6 pt-5 pr-14 pb-2 @max-md:px-4 @max-md:pr-14">
              <DialogHeader className="min-w-[min(100%,24rem)] flex-1">
                <DialogTitle>Models</DialogTitle>
                <DialogDescription>
                  Star the models you use: the model menu lists them first.{' '}
                  {/* Touch has no drag: a narrow dialog says what a tap does. */}
                  <span className="@max-md:hidden">
                    Drag to arrange them.
                    {startsNewChats
                      ? ' A new chat starts on your last chat’s model, or the first one here.'
                      : null}
                  </span>
                  <span className="@md:hidden">
                    Tap a model to add it or take it out.
                  </span>
                </DialogDescription>
              </DialogHeader>
              <div className="flex max-w-full shrink-0 items-center gap-2 @max-md:w-full">
                <div className="flex h-control-md w-56 min-w-0 items-center @max-md:w-auto @max-md:flex-1 gap-2 rounded-md border border-border ps-2.5 pe-1 focus-within:border-ring focus-within:ring-3 focus-within:ring-ring/20 dark:border-edge">
                  <Search
                    className="size-4 shrink-0 text-ink-faint"
                    aria-hidden
                  />
                  <input
                    ref={searchRef}
                    type="search"
                    value={query}
                    onChange={(event) => setQuery(event.target.value)}
                    onKeyDown={(event) => {
                      // Escape with a query typed clears it; the next one
                      // closes the dialog.
                      if (event.key === 'Escape' && query !== '') {
                        event.preventDefault()
                        event.stopPropagation()
                        setQuery('')
                      }
                    }}
                    placeholder="Search models"
                    // Read-only while an add waits to open its settings, so
                    // the result being added cannot be filtered away.
                    readOnly={addBusy}
                    aria-label="search models"
                    autoComplete="off"
                    spellCheck={false}
                    className="h-full min-w-0 flex-1 bg-transparent text-sm text-ink outline-none placeholder:text-ink-faint [&::-webkit-search-cancel-button]:hidden"
                  />
                  {query ? (
                    <IconButton
                      label="Clear search"
                      size="xs"
                      disabled={addBusy}
                      onClick={() => {
                        setQuery('')
                        searchRef.current?.focus()
                      }}
                    >
                      <X className="size-4" aria-hidden />
                    </IconButton>
                  ) : null}
                </div>
                <Button
                  type="button"
                  variant="secondary"
                  aria-label="Add a provider"
                  disabled={disabled || addBusy}
                  onClick={() => setView({ kind: 'add-provider' })}
                  className="bg-transparent"
                >
                  <Plus aria-hidden className="text-ink-faint" />
                  Add provider
                </Button>
              </div>
            </div>
            <div
              className="min-h-0 flex-1 overflow-y-auto px-6 pb-6 @max-md:px-4"
              onScroll={onCatalogScroll}
            >
              {/* The favorites stay put while the catalog scrolls under them,
 in one height however many there are, so a click on a star never moves
 the catalog; the third row peeks out when they scroll:
 a model found far down a long column is still one drag
 up to a slot that is on screen. The sticky block wears
 the dialog's own surface, full-bleed, so the rows pass
 behind it; a hairline appears at its foot once anything
 has scrolled under. */}
              <div
                data-pinned-slots
                data-scrolled={scrolled || undefined}
                className={cn(
                  'sticky top-0 z-10 -mx-6 bg-dialog-surface px-6 pt-4 pb-4',
                  /* Narrow: tall cards would leave the catalog a sliver, and
                     touch cannot drag anyway, so the favorites are a short
                     list that scrolls away. */
                  '@max-md:static @max-md:-mx-4 @max-md:px-4',
                  scrolled &&
                    'shadow-[0_1px_0_var(--color-edge)] @max-md:shadow-none',
                )}
              >
                <ul
                  ref={favoritesRef}
                  tabIndex={-1}
                  aria-label="favorite models"
                  className="grid h-38 grid-cols-1 content-start gap-2 overflow-y-auto outline-none @md:h-76 @md:grid-cols-3 @md:gap-3 @3xl:grid-cols-5"
                >
                  {slots.map((slot, index) => {
                    const option = slot ? optionsById.get(slot.id) : undefined
                    const providerId = slot ? providerForModel(slot.id) : null
                    const provider = providerId
                      ? providerById.get(providerId)
                      : undefined
                    const providerLabel =
                      providerName(providerId, provider?.display_name) ?? ''
                    const over = overSlot === index
                    return (
                      <li
                        key={slot?.id ?? `empty-${index}`}
                        data-pinned-slot={index}
                        draggable={Boolean(slot) && !disabled}
                        onDragStart={
                          slot
                            ? (event) => onDragStart(event, slot.id)
                            : undefined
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
                        className={cn(
                          'relative h-32 @max-md:h-12',
                          !slot && pinned.length > 0 && '@max-md:hidden',
                        )}
                      >
                        {/* The card is what moves: a favorite that changes place
 slides to its new place. */}
                        <motion.div
                          layoutId={slot ? `pinned-${slot.id}` : undefined}
                          layout={
                            slot && !reduceMotion ? 'position' : undefined
                          }
                          initial={false}
                          transition={{
                            layout: reduceMotion
                              ? { duration: 0 }
                              : { duration: 0.2, ease: [0.2, 0, 0, 1] },
                          }}
                          className={cn(
                            'group absolute inset-0 flex flex-col items-center justify-center gap-1.5 rounded-xl p-3 text-center transition-colors',
                            // Narrow: one row (mark, name, effort, Default, remove).
                            '@max-md:flex-row @max-md:justify-start @max-md:gap-3 @max-md:rounded-lg @max-md:py-0 @max-md:pr-1.5 @max-md:pl-3 @max-md:text-left',
                            slot
                              ? 'cursor-grab bg-panel-raised border border-border active:cursor-grabbing dark:border-edge'
                              : 'border border-dashed border-border dark:border-edge',
                            over && 'bg-surface-hover ring-ring/50',
                            slot && dragId === slot.id && 'opacity-50',
                          )}
                        >
                          {slot && startsNewChats && index === 0 ? (
                            <span
                              className={cn(
                                eyebrowClassName,
                                'absolute top-2 left-2 rounded-sm bg-surface px-1.5 py-0.5 text-ink-faint',
                                '@max-md:static @max-md:order-3 @max-md:shrink-0',
                              )}
                            >
                              Default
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
                                className="size-7 shrink-0 text-ink @max-md:size-6"
                              />
                              <span className="max-w-full shrink-0 truncate text-sm text-ink @max-md:min-w-0 @max-md:flex-1 @max-md:shrink">
                                {formatModelLabel(option.label)}
                              </span>
                              <span
                                className={cn(
                                  eyebrowClassName,
                                  'text-ink-faint @max-md:order-2 @max-md:shrink-0',
                                  // A narrow row names only a chosen effort.
                                  slot.effort === 'default' && '@max-md:hidden',
                                )}
                              >
                                {slot.effort === 'default'
                                  ? 'Model default'
                                  : formatEffortLabel(slot.effort)}
                              </span>
                              <ModelIdentityMeta
                                providerId={providerId}
                                providerLabel={providerLabel}
                                provider={provider}
                                account={accountOf(accounts, providerId)}
                                className="max-w-full text-xs @max-md:hidden"
                              />
                              {!disabled ? (
                                // Remove shows on the slot's hover or when the
                                // keyboard lands on it.
                                <span className="absolute top-1.5 right-1.5 flex opacity-0 transition-opacity group-hover:opacity-100 has-focus-visible:opacity-100 @max-md:static @max-md:order-4 @max-md:opacity-100">
                                  <IconButton
                                    label={`Remove ${formatModelLabel(option.label)} from favorites`}
                                    size="sm"
                                    onClick={() => {
                                      // The card goes, and its button with it.
                                      favoritesRef.current?.focus()
                                      togglePin(slot.id)
                                    }}
                                  >
                                    <X className="size-4" aria-hidden />
                                  </IconButton>
                                </span>
                              ) : null}
                            </>
                          ) : (
                            <span className="text-sm text-ink-faint">
                              <span className="@max-md:hidden">
                                Drop a model here
                              </span>
                              <span className="@md:hidden">
                                No favorites yet
                              </span>
                            </span>
                          )}
                        </motion.div>
                      </li>
                    )
                  })}
                </ul>
              </div>

              <section
                aria-label="model catalog"
                onDragOver={(event) => {
                  if (dragId && isPinned(pinned, dragId)) event.preventDefault()
                }}
                onDrop={dropOnLibrary}
                className="mt-4 grid gap-x-6 gap-y-8 [grid-template-columns:repeat(auto-fill,minmax(14rem,1fr))]"
              >
                {searching && columns.length > 0 ? (
                  // A search is one list, no provider headings: each row
                  // names its provider; one needing setup is one row.
                  <section
                    aria-label="matching models"
                    data-library-search
                    className="col-span-full min-w-0"
                  >
                    <ul className="flex flex-col gap-2">
                      {columns.flatMap((column) =>
                        column.usable
                          ? column.options.map((option) =>
                              renderLibraryRow(option, column, true),
                            )
                          : [
                              <li key={`configure:${column.id}`}>
                                <Pressable
                                  disabled={disabled}
                                  data-configure-provider={column.id}
                                  onClick={() =>
                                    setView({ kind: 'provider', id: column.id })
                                  }
                                  className="flex h-11 w-full items-center gap-2 rounded-md border border-dashed border-border px-3 text-left text-sm text-ink-faint hover:bg-surface-hover hover:text-ink dark:border-edge"
                                >
                                  <ProviderIcon
                                    iconSvg={
                                      column.provider?.icon_svg ??
                                      bundledProviderMark(column.id)
                                    }
                                    label={column.label}
                                    providerId={column.id}
                                    className="text-ink-faint"
                                  />
                                  <span className="min-w-0 truncate">
                                    {column.unavailable
                                      ? `${column.label} not loaded`
                                      : `Configure ${column.label}`}
                                  </span>
                                </Pressable>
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
                    <h3 className="mb-3 flex h-6 items-center gap-2 text-sm text-ink-faint">
                      <ProviderIcon
                        iconSvg={
                          column.provider?.icon_svg ??
                          bundledProviderMark(column.id)
                        }
                        label={column.label}
                        providerId={column.id}
                        className="text-ink-faint"
                      />
                      <span className="min-w-0 truncate">{column.label}</span>
                      <ConnectionIcon
                        kind={connectionKindOf(
                          column.id,
                          column.provider,
                          accountOf(accounts, column.id),
                        )}
                      />
                      <AccountTag
                        account={accountOf(accounts, column.id)}
                        className="max-w-24"
                      />
                      {column.usable ? (
                        <Button
                          type="button"
                          variant="quiet"
                          size="xs"
                          onClick={() =>
                            setView({ kind: 'provider', id: column.id })
                          }
                          className="-mr-2 ml-auto"
                        >
                          Configure
                        </Button>
                      ) : null}
                    </h3>
                    {column.usable ? (
                      <ul className="flex flex-col gap-2">
                        {column.options.map((option) =>
                          renderLibraryRow(option, column, false),
                        )}
                      </ul>
                    ) : (
                      <Pressable
                        disabled={disabled}
                        onClick={() =>
                          setView({ kind: 'provider', id: column.id })
                        }
                        className="flex h-control-touch w-full items-center justify-center rounded-md border border-dashed border-border px-3 text-sm text-ink-faint hover:bg-surface-hover hover:text-ink dark:border-edge"
                      >
                        {column.unavailable
                          ? `${column.label} not loaded`
                          : `Configure ${column.label}`}
                      </Pressable>
                    )}
                  </section>
                ))}
                {searching ? (
                  <AddProviderPanel
                    query={query}
                    providers={providers}
                    onMatchCount={setRegistryMatches}
                    onBusyChange={setAddBusy}
                    disabled={disabled}
                    onConfigureProvider={(id) =>
                      setView({ kind: 'provider', id })
                    }
                  />
                ) : null}
                {searching && columns.length === 0 && registryMatches === 0 ? (
                  <p className="col-span-full py-10 text-center text-sm text-ink-faint">
                    No model or provider matches &ldquo;{query.trim()}&rdquo;.
                  </p>
                ) : null}
              </section>
            </div>
          </>
        ) : (
          <div className="flex min-h-0 flex-1 flex-col font-inter">
            <div className="flex shrink-0 items-center gap-3 px-5 pt-4 pb-3 pr-14">
              <IconButton
                label="back to models"
                tooltip="Back to models"
                size="lg"
                disabled={addBusy}
                onClick={() =>
                  guard.tryNavigate(() => setView({ kind: 'library' }))
                }
              >
                <ArrowLeft className="size-4" aria-hidden />
              </IconButton>
              {view.kind === 'provider' ? (
                <ProviderIcon
                  iconSvg={providerById.get(view.id)?.icon_svg}
                  label={
                    providerName(
                      view.id,
                      providerById.get(view.id)?.display_name,
                    ) ?? view.id
                  }
                  providerId={view.id}
                  className="size-6 text-ink"
                />
              ) : null}
              <div className="min-w-0 flex-1">
                <DialogTitle className="text-lg font-semibold">
                  {view.kind === 'provider'
                    ? (providerName(
                        view.id,
                        providerById.get(view.id)?.display_name,
                      ) ?? view.id)
                    : 'Add a provider'}
                </DialogTitle>
                <DialogDescription className="text-body text-ink-faint">
                  {view.kind === 'provider'
                    ? 'Credentials and provider-specific settings.'
                    : 'Provider workers from the workers registry.'}
                </DialogDescription>
              </div>
            </div>
            <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
              {view.kind === 'provider' ? (
                <ProviderConfigurationPanel
                  providerId={view.id}
                  onDirtyChange={guard.setDirty}
                />
              ) : (
                <AddProviderPanel
                  disabled={disabled}
                  onBusyChange={setAddBusy}
                  onConfigureProvider={(id) =>
                    setView({ kind: 'provider', id })
                  }
                />
              )}
            </div>
          </div>
        )}
      </DialogContent>
    </Dialog>
  )
}
