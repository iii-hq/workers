import { ArrowLeft, Plus, Search, X } from '@iii-workers/icons'
import { type CSSProperties, useEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { useModelAccounts } from '@/hooks/use-provider-accounts-value'
import {
  discoveryBlocksModels,
  type ProviderListEntry,
} from '@/lib/models-catalog'
import { accountOf } from '@/lib/provider-accounts'
import { connectionKindOf } from '@/lib/provider-connection'
import { useUnsavedGuard } from '@/pages/Configuration/tabs/WorkersTab/useUnsavedGuard'
import type { ModelOption } from '@/types/chat'
import {
  AddProviderPanel,
  type AddProviderPanelProps,
} from './AddProviderPanel'
import { AccountTag, ConnectionIcon } from './ModelIdentity'
import { providerForModel, providerName } from './model-picker-presentation'
import { ProviderConfigurationPanel } from './ProviderConfigurationPanel'
import { ProviderIcon } from './ProviderIcon'

export type LibraryView =
  | { kind: 'providers' }
  | { kind: 'provider'; id: string }
  | { kind: 'add-provider' }

interface ModelLibraryDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  options: ModelOption[]
  providers: ProviderListEntry[]
  /** The page the dialog opens on (⌘K opens a provider's settings directly). */
  initialView?: LibraryView
  /** The search the list opens with (⌘K hands over what was typed). */
  initialQuery?: string
  registryWorkers?: AddProviderPanelProps['registryWorkers']
}

const countLabel = (count: number) =>
  `${count} ${count === 1 ? 'model' : 'models'}`

/** Every provider of iii's own loop, declared or known by its models. */
function providerCards(options: ModelOption[], providers: ProviderListEntry[]) {
  const counts = new Map<string, number>()
  for (const option of options) {
    const id = providerForModel(option.id)
    if (id) counts.set(id, (counts.get(id) ?? 0) + 1)
  }
  const ids = new Set([...counts.keys(), ...providers.map(({ id }) => id)])
  return [...ids]
    .sort((a, b) => a.localeCompare(b))
    .map((id) => {
      const provider = providers.find((one) => one.id === id)
      const count = counts.get(id) ?? 0
      return {
        id,
        label: providerName(id, provider?.display_name) ?? id,
        provider,
        state:
          provider?.available === false
            ? 'Not running'
            : discoveryBlocksModels(provider)
              ? 'Needs attention'
              : count > 0
                ? countLabel(count)
                : 'Not set up',
      }
    })
}

/**
 * The providers of iii's own loop: which there are, the settings of each, and
 * how to add one. Models are picked and starred in the model picker alone.
 */
export function ModelLibraryDialog({
  open,
  onOpenChange,
  options,
  providers,
  initialView,
  initialQuery,
  registryWorkers,
}: ModelLibraryDialogProps) {
  const [view, setView] = useState<LibraryView>({ kind: 'providers' })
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
  const searchRef = useRef<HTMLInputElement>(null)
  // Each opening starts where it was asked to: the list, a provider's
  // settings or the add page, with any search already typed.
  useEffect(() => {
    if (!open) return
    setView(initialView ?? { kind: 'providers' })
    setQuery(initialQuery ?? '')
  }, [open, initialView, initialQuery])
  const guard = useUnsavedGuard()
  const providerById = new Map(providers.map((p) => [p.id, p]))
  const accounts = useModelAccounts(providers)
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean)
  const searching = words.length > 0
  const cards = providerCards(options, providers).filter(({ id, label }) =>
    words.every((word) => `${label} ${id}`.toLowerCase().includes(word)),
  )

  const handleOpenChange = (next: boolean) => {
    if (next) {
      onOpenChange(true)
      return
    }
    guard.tryNavigate(() => {
      setView({ kind: 'providers' })
      setQuery('')
      onOpenChange(false)
    })
  }

  return (
    <Dialog open={open} onOpenChange={handleOpenChange}>
      <DialogContent
        style={{ '--dialog-max-width': '44rem' } as CSSProperties}
        // A fixed height, not a cap: the dialog is centred, so a box that
        // shrank as the search narrowed the list moved the search field
        // away from the caret on every keystroke.
        className="@container flex h-[min(88dvh,900px)] flex-col gap-0 overflow-hidden p-0"
      >
        {view.kind === 'providers' ? (
          <>
            {/* Title leads, the dialog's two controls trail on the same row
                (pr-14 clears the close button); in a narrow dialog they wrap
                under the description instead of squeezing it. */}
            <div className="flex shrink-0 flex-wrap items-start gap-x-6 gap-y-3 px-6 pt-5 pr-14 pb-4 @max-md:px-4 @max-md:pr-14">
              <DialogHeader className="min-w-48 flex-1">
                <DialogTitle>Providers</DialogTitle>
                <DialogDescription>
                  Who serves the models you pick for iii.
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
                    placeholder="Search providers"
                    // Read-only while an add waits to open its settings, so
                    // the result being added cannot be filtered away.
                    readOnly={addBusy}
                    aria-label="search providers"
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
                  disabled={addBusy}
                  onClick={() => setView({ kind: 'add-provider' })}
                  className="bg-transparent"
                >
                  <Plus aria-hidden className="text-ink-faint" />
                  Add provider
                </Button>
              </div>
            </div>
            <section
              aria-label="providers"
              className="grid min-h-0 flex-1 content-start gap-x-6 gap-y-6 overflow-y-auto px-6 pb-6 [grid-template-columns:repeat(auto-fill,minmax(14rem,1fr))] @max-md:px-4"
            >
              {cards.map(({ id, label, provider, state }) => (
                <section
                  key={id}
                  aria-label={label}
                  data-provider-group={id}
                  className="min-w-0"
                >
                  <h3 className="mb-3 flex h-6 items-center gap-2 text-sm text-ink-faint">
                    <ProviderIcon
                      iconSvg={provider?.icon_svg}
                      label={label}
                      providerId={id}
                    />
                    <span className="min-w-0 truncate">{label}</span>
                    <ConnectionIcon
                      kind={connectionKindOf(
                        id,
                        provider,
                        accountOf(accounts, id),
                      )}
                    />
                    <AccountTag
                      account={accountOf(accounts, id)}
                      className="max-w-24"
                    />
                  </h3>
                  <Pressable
                    aria-label={`Configure ${label}: ${state}`}
                    disabled={addBusy}
                    onClick={() => setView({ kind: 'provider', id })}
                    className="flex h-control-touch w-full items-center justify-between gap-2 rounded-md bg-panel-raised px-3 text-sm text-ink ring-1 ring-border hover:bg-surface-hover dark:ring-edge"
                  >
                    <span className="min-w-0 truncate">{state}</span>
                    <span className="shrink-0 text-ink-faint">Configure</span>
                  </Pressable>
                </section>
              ))}
              {searching ? (
                <AddProviderPanel
                  query={query}
                  {...discovery}
                  providers={providers}
                  onMatchCount={setRegistryMatches}
                  onBusyChange={setAddBusy}
                  onConfigureProvider={(id) =>
                    setView({ kind: 'provider', id })
                  }
                />
              ) : null}
              {searching && cards.length === 0 && registryMatches === 0 ? (
                <p className="col-span-full py-10 text-center text-sm text-ink-faint">
                  No provider matches &ldquo;{query.trim()}&rdquo;.
                </p>
              ) : null}
            </section>
          </>
        ) : (
          <div className="flex min-h-0 flex-1 flex-col font-inter">
            <div className="flex shrink-0 items-center gap-3 px-5 pt-4 pb-3 pr-14">
              <IconButton
                label="back to providers"
                tooltip="Back to providers"
                size="lg"
                disabled={addBusy}
                onClick={() =>
                  guard.tryNavigate(() => setView({ kind: 'providers' }))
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
                  className="size-6"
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
                  {...discovery}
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
