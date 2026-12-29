import { Check, Plus, RefreshCw } from '@iii-workers/icons'
import { useCallback, useEffect, useMemo, useState } from 'react'
import {
  RegistrySearch,
  useRegistryProviders,
} from '@/components/RegistrySearch'
import { Button } from '@/components/shadcn/button'
import { Pressable } from '@/components/ui/Pressable'
import { Skeleton } from '@/components/ui/Skeleton'
import { useWorkersChanged } from '@/hooks/use-workers-changed'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { providerLogo } from '@/lib/logos'
import type { ProviderListEntry } from '@/lib/models-catalog'
import { providerInitial } from '@/lib/provider-icon'
import {
  startProviderInstall,
  useProviderInstalls,
} from '@/lib/provider-installs'
import { cn } from '@/lib/utils'
import {
  providerIdForRegistryWorker,
  type RegistryWorker,
  registryWorkerMatchesProvider,
} from '@/lib/workers-registry'
import { fetchEngineWorkersList } from '@/pages/Workers/api/workers'
import { formatProviderLabel } from './model-picker-presentation'
import { ProviderIcon } from './ProviderIcon'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

/**
 * The provider's logo on a quiet square tile, installed or not; else its
 * initial.
 */
function ProviderTile({
  iconSvg,
  providerId,
  label,
}: {
  iconSvg: string | null | undefined
  providerId: string
  label: string
}) {
  return (
    <span
      aria-hidden
      className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-muted ring-1 ring-inset ring-border"
    >
      {providerLogo(providerId, iconSvg) ? (
        <ProviderIcon
          iconSvg={iconSvg}
          providerId={providerId}
          label={label}
          className="size-5 sm:size-4"
        />
      ) : (
        <span className="font-inter text-sm font-semibold text-ink-faint">
          {providerInitial(label)}
        </span>
      )}
    </span>
  )
}

/** The dashed action of a search result: the Providers dialog's own setup look. */
const SEARCH_ACTION_CLASS =
  'flex h-control-touch w-full items-center justify-center gap-2 rounded-md border border-dashed border-border px-3 text-sm text-ink-faint hover:bg-surface-hover hover:text-ink dark:border-edge'

/**
 * After Add, how long the panel waits for the new provider to register
 * before it stops holding the dialog: it opens the provider's settings the
 * moment it appears; past this the row offers Configure instead.
 */
export const AUTO_CONFIGURE_TIMEOUT_MS = 5_000

/** Every label a row's button can show, for its fixed width. */
const ROW_ACTION_LABELS = [
  'Add',
  'Adding',
  'Starting',
  'Installed',
  'Configure',
  'Retry',
] as const

/** Base id for the browser-local `engine::on-workers-changed` handler. */
const PROVIDER_ADD_WATCH_FN = 'ade::provider-add-watch'

export interface AddProviderPanelProps {
  /** Providers already declared to the router; defaults to the chat context. */
  providers?: ProviderListEntry[]
  /** Deterministic registry rows for stories/tests; omitted loads the registry. */
  registryWorkers?: RegistryWorker[] | null
  onManualResult?: (workers: RegistryWorker[]) => void
  /** Engine worker names already connected; omitted probes the engine. */
  installedWorkerNames?: readonly string[]
  /** Jump to a present provider's configuration once it is installed. */
  onConfigureProvider?: (providerId: string) => void
  /**
   * Search results mode (the Providers dialog's search): only providers whose
   * name or worker name has every word, under an "Available to add" heading,
   * with no footnote, scroll area or empty and loading states; nothing renders
   * when nothing matches.
   */
  query?: string
  /**
   * As plain rows in a list of the host's own, which scrolls: no scroll area
   * or footnote here, and with a `query` only the rows that match.
   */
  flow?: boolean
  /**
   * How many registry providers match `query` (`null` while the registry
   * loads); the dialog's empty state reads it.
   */
  onMatchCount?: (count: number | null) => void
  /**
   * True while an Add waits (up to `AUTO_CONFIGURE_TIMEOUT_MS`) to open the
   * new provider's settings; the host disables its own controls meanwhile.
   */
  onBusyChange?: (busy: boolean) => void
  disabled?: boolean
  className?: string
}

/**
 * Every provider worker the public registry publishes, with a one-tap add.
 * Adding runs `compose::add` — exactly what `iii call compose::add` does in
 * a terminal — and the row shows it adding until
 * the add settles. A worker added from a terminal shows as installed once it
 * connects. Once the worker registers with the router the
 * picker's provider list updates on its own; this panel only has to offer
 * the configuration shortcut.
 */
export function AddProviderPanel({
  providers,
  registryWorkers,
  onManualResult,
  installedWorkerNames,
  onConfigureProvider,
  query,
  flow = false,
  onMatchCount,
  onBusyChange,
  disabled,
  className,
}: AddProviderPanelProps) {
  const ctx = useConversationsCtxOptional()
  const live = ctx?.backend.id === 'real'
  const presentProviders = providers ?? ctx?.presentProviders ?? []
  const registry = useRegistryProviders({
    provided: registryWorkers,
    onManualResult,
  })
  const [installed, setInstalled] = useState<ReadonlySet<string>>(
    () => new Set(installedWorkerNames ?? []),
  )
  // Shared with every other Add a provider surface, so an install outlives
  // this panel (a cleared search, a closed page) and is never started twice.
  const adds = useProviderInstalls()
  // The worker an Add is waiting on to open its settings; null once it opens,
  // fails or the wait runs out.
  const [awaiting, setAwaiting] = useState<string | null>(null)

  // Workers already connected, read again whenever one connects or leaves,
  // so a worker added from a terminal drops out of the list too.
  const refreshInstalled = useCallback(() => {
    void fetchEngineWorkersList()
      .then((list) => {
        const names = list.workers
          .map((worker) => worker.name)
          .filter((name): name is string => typeof name === 'string')
        setInstalled((current) => new Set([...current, ...names]))
      })
      .catch(() => undefined)
  }, [])

  useEffect(() => {
    if (installedWorkerNames !== undefined) {
      setInstalled(new Set(installedWorkerNames))
      return
    }
    if (live) refreshInstalled()
  }, [installedWorkerNames, live, refreshInstalled])

  useWorkersChanged({
    enabled: live && installedWorkerNames === undefined,
    fnId: PROVIDER_ADD_WATCH_FN,
    onChange: refreshInstalled,
  })

  const addWorker = useCallback(
    (name: string) => {
      if (!live || disabled) return
      startProviderInstall(name)
      if (onConfigureProvider) setAwaiting(name)
    },
    [disabled, live, onConfigureProvider],
  )

  // Providers already running are left out — this page is for what is missing.
  // A worker added from here stays listed through its lifecycle so the
  // operator sees it finish and can jump straight to its configuration.
  const rows = useMemo(() => {
    // A one-time search expires on close. Keep only the install names from
    // this session so progress, Retry and Configure survive the next opening.
    const workers = registry.manualReason
      ? Array.from(adds.keys(), (name) => ({
          name,
          version: null,
          description: null,
        }))
      : (registry.workers ?? [])
    return workers
      .map((worker) => {
        const present = presentProviders.find((provider) =>
          registryWorkerMatchesProvider(worker.name, provider.id),
        )
        const providerId = providerIdForRegistryWorker(worker.name)
        return {
          worker,
          present,
          providerId,
          iconSvg: present?.icon_svg,
          installed:
            installed.has(worker.name) ||
            present !== undefined ||
            adds.get(worker.name)?.kind === 'done',
          add: adds.get(worker.name),
          label:
            present?.display_name ??
            formatProviderLabel(providerId) ??
            worker.name,
        }
      })
      .filter((row) => !row.installed || row.add !== undefined)
  }, [
    adds,
    installed,
    presentProviders,
    registry.manualReason,
    registry.workers,
  ])
  const everythingInstalled =
    (registry.workers?.length ?? 0) > 0 && rows.length === 0
  const searchMode = query !== undefined && !flow
  const words = (query ?? '').trim().toLowerCase().split(/\s+/).filter(Boolean)
  const filters = searchMode || (flow && words.length > 0)
  const shownRows = filters
    ? rows.filter((row) => {
        const haystack = `${row.label} ${row.worker.name}`.toLowerCase()
        return (
          words.length > 0 && words.every((word) => haystack.includes(word))
        )
      })
    : rows
  // Unknown until a read succeeds: a failed read is not "no providers".
  const matchCount =
    registry.workers === null || registry.error ? null : shownRows.length
  useEffect(() => {
    onMatchCount?.(matchCount)
  }, [matchCount, onMatchCount])

  // The wait after Add: the provider's settings open the moment it
  // registers; a failure or the timeout releases the dialog, and the row
  // then offers Retry or Configure.
  useEffect(() => {
    if (awaiting === null) return
    const timer = window.setTimeout(
      () => setAwaiting(null),
      AUTO_CONFIGURE_TIMEOUT_MS,
    )
    return () => window.clearTimeout(timer)
  }, [awaiting])
  useEffect(() => {
    if (awaiting === null) return
    const row = rows.find((candidate) => candidate.worker.name === awaiting)
    if (row?.present && onConfigureProvider) {
      setAwaiting(null)
      onConfigureProvider(row.present.id)
    } else if (!row || row.add?.kind === 'failed') {
      setAwaiting(null)
    }
  }, [awaiting, rows, onConfigureProvider])
  const busy = awaiting !== null
  useEffect(() => {
    onBusyChange?.(busy)
  }, [busy, onBusyChange])
  useEffect(() => () => onBusyChange?.(false), [onBusyChange])

  /**
   * One row's action. It is always the same button whatever the state (Add,
   * Adding, Configure, Retry), so the focus stays on it through an add:
   * swapping it for a label dropped the focus, and the menu's focus trap then
   * moved it to the list's last button, scrolling the added row off screen.
   */
  const actionFor = (row: (typeof rows)[number]) => {
    const adding = row.add?.kind === 'adding'
    const failed = row.add?.kind === 'failed'
    const waiting = awaiting === row.worker.name
    const blocked = disabled || (busy && !waiting)
    if (failed) {
      return {
        label: 'Retry',
        ariaLabel: `Retry adding ${row.label}`,
        icon: 'retry' as const,
        pending: false,
        keepsFocus: false,
        inert: blocked || !live,
        run: () => addWorker(row.worker.name),
      }
    }
    // Pending while the install runs, and during the wait for the new
    // provider to register (which opens its settings by itself).
    if (adding || waiting) {
      const starting = !adding && row.installed
      return {
        label: starting ? 'Starting' : 'Adding',
        ariaLabel: `${starting ? 'Starting' : 'Adding'} ${row.label}`,
        icon: 'spin' as const,
        pending: true,
        keepsFocus: true,
        inert: true,
        run: () => undefined,
      }
    }
    if (row.installed) {
      // Past the wait, Configure is offered whether or not the provider has
      // registered yet: its settings live in the router's configuration.
      if (onConfigureProvider) {
        const id = row.present?.id ?? row.providerId
        return {
          label: 'Configure',
          ariaLabel: `Configure ${row.label}`,
          icon: null,
          pending: false,
          keepsFocus: false,
          inert: blocked,
          run: () => onConfigureProvider(id),
        }
      }
      return {
        label: row.present ? 'Installed' : 'Starting',
        ariaLabel: `${row.label} ${row.present ? 'installed' : 'starting'}`,
        icon: 'check' as const,
        pending: false,
        keepsFocus: true,
        inert: true,
        run: () => undefined,
      }
    }
    const verb = searchMode ? 'Add provider' : 'Add'
    return {
      label: verb,
      ariaLabel: `${verb} ${row.label}`,
      icon: 'add' as const,
      pending: false,
      keepsFocus: false,
      inert: blocked || !live,
      run: () => addWorker(row.worker.name),
    }
  }
  const actionIcon = (icon: 'retry' | 'spin' | 'check' | 'add' | null) =>
    icon === 'retry' ? (
      <RefreshCw className="size-4" aria-hidden />
    ) : icon === 'spin' ? (
      <RefreshCw className="size-4 animate-spin" aria-hidden />
    ) : icon === 'check' ? (
      <Check className="size-4" aria-hidden />
    ) : icon === 'add' ? (
      <Plus className="size-4 text-ink-faint" aria-hidden />
    ) : null

  const providerList = (
    <ul
      // biome-ignore lint/a11y/noRedundantRoles: keep list semantics when CSS resets remove markers.
      role="list"
      aria-label="providers in the workers registry"
      className="flex flex-col"
    >
      {shownRows.map((row) => {
        const { worker, providerId, iconSvg, add, label } = row
        const failed = add?.kind === 'failed'
        return (
          <li
            key={worker.name}
            className="flex items-center gap-3 rounded-md px-2 py-2.5 hover:bg-surface-hover"
          >
            <ProviderTile
              iconSvg={iconSvg}
              providerId={providerId}
              label={label}
            />
            <div className="flex min-w-0 flex-1 flex-col gap-0.5">
              <div className="flex min-w-0 items-baseline gap-2">
                <span className="shrink-0 font-inter text-base font-medium text-ink sm:text-sm">
                  {label}
                </span>
                <span className="hidden min-w-0 truncate font-mono text-xs text-ink-faint sm:inline">
                  {worker.name}
                  {worker.version ? `@${worker.version}` : ''}
                </span>
              </div>
              {worker.description ? (
                <p className="line-clamp-2 font-inter text-sm leading-snug text-pretty text-ink-faint sm:text-xs">
                  {worker.description}
                </p>
              ) : null}
              {failed ? (
                <span
                  role="alert"
                  className="font-mono text-meta text-alert break-all"
                >
                  {add.error}
                </span>
              ) : null}
            </div>
            <div className="flex shrink-0 items-center">
              {(() => {
                const action = actionFor(row)
                return (
                  <Button
                    type="button"
                    variant="secondary"
                    aria-label={action.ariaLabel}
                    aria-busy={action.pending || undefined}
                    // The row being added is never disabled: a disabled
                    // button drops the focus, and the menu's focus trap then
                    // jumped to the list's last button. Pending, a click
                    // does nothing; every other row waits disabled.
                    disabled={action.inert && !action.keepsFocus}
                    onClick={() => {
                      if (!action.inert) action.run()
                    }}
                  >
                    {/* Every label the button can wear sits stacked and
                        hidden under the shown one, so the button is as wide
                        as its widest state and Add → Adding → Configure never
                        moves the row. */}
                    <span className="grid">
                      {ROW_ACTION_LABELS.map((ghost) => (
                        <span
                          key={ghost}
                          aria-hidden
                          className="invisible col-start-1 row-start-1 flex items-center justify-center gap-1.5"
                        >
                          <span className="size-4" />
                          {ghost}
                        </span>
                      ))}
                      <span className="col-start-1 row-start-1 flex items-center justify-center gap-1.5">
                        {actionIcon(action.icon)}
                        {action.label}
                      </span>
                    </span>
                  </Button>
                )
              })()}
            </div>
          </li>
        )
      })}
    </ul>
  )

  if (registry.manualReason) {
    return (
      <div
        className={cn(
          'min-w-0',
          searchMode
            ? 'col-span-full'
            : !flow && 'min-h-0 flex-1 overflow-y-auto',
          className,
        )}
      >
        <RegistrySearch
          reason={registry.manualReason}
          trigger={registry.trigger}
          searching={registry.searching}
          searchOnce={registry.searchOnce}
          failed={registry.error}
          disabled={disabled || busy}
        />
        {shownRows.length > 0 && providerList}
      </div>
    )
  }

  if (searchMode && registry.error && words.length > 0) {
    return (
      <section
        aria-label="providers to add"
        className={cn('min-w-0', className)}
      >
        <h3 className="mb-3 flex h-6 items-center text-sm text-ink-faint">
          Providers to add
        </h3>
        <div
          role="alert"
          className="flex min-h-11 items-center justify-between gap-3 rounded-md border border-dashed border-border px-3 py-2 text-sm text-ink-faint dark:border-edge"
        >
          <span>
            {registry.searching
              ? 'Searching the registry…'
              : 'The workers registry is unreachable.'}
          </span>
          <Button
            variant="ghost"
            size="xs"
            ref={registry.trigger}
            aria-busy={registry.searching}
            aria-disabled={registry.searching}
            onClick={registry.searching ? undefined : registry.searchOnce}
            className="shrink-0"
          >
            Retry
          </Button>
        </div>
      </section>
    )
  }

  if (searchMode) {
    // Each match is one more provider column in the Providers dialog's grid,
    // built like a column still to configure: the provider's mark and name,
    // then one dashed action. `contents` lets the columns join that grid.
    return (
      <div className={cn('contents', className)}>
        {registry.result}
        {shownRows.map((row) => {
          const { worker, providerId, iconSvg, installed, add, label } = row
          const failed = add?.kind === 'failed'
          const action = actionFor(row)
          return (
            <section
              key={worker.name}
              aria-label={label}
              data-registry-provider={worker.name}
              className="min-w-0"
            >
              <h3 className="mb-3 flex h-6 items-center gap-2 text-sm text-ink-faint">
                <ProviderIcon
                  iconSvg={iconSvg}
                  label={label}
                  providerId={providerId}
                />
                <span className="min-w-0 truncate">{label}</span>
                <span className="ml-auto shrink-0 text-xs">
                  {installed ? 'Installed' : 'Not installed'}
                </span>
              </h3>
              <Pressable
                aria-label={action.ariaLabel}
                aria-disabled={action.inert || undefined}
                aria-busy={action.pending || undefined}
                onClick={() => {
                  if (!action.inert) action.run()
                }}
                className={cn(
                  SEARCH_ACTION_CLASS,
                  'tabular-nums',
                  action.inert &&
                    'cursor-default hover:bg-transparent hover:text-ink-faint',
                  action.inert && !action.pending && 'opacity-40',
                )}
              >
                {actionIcon(action.icon)}
                {action.label === 'Configure'
                  ? `Configure ${label}`
                  : action.label}
              </Pressable>
              {failed ? (
                <p
                  role="alert"
                  className="mt-2 font-mono text-xs break-all text-alert"
                >
                  {add.error}
                </p>
              ) : null}
            </section>
          )
        })}
      </div>
    )
  }

  return (
    <div className={cn(!flow && 'flex min-h-0 flex-1 flex-col', className)}>
      <div
        className={flow ? '-mx-2' : 'min-h-0 flex-1 overflow-y-auto px-3 pb-3'}
      >
        {registry.result}
        {registry.workers === null ? (
          <div
            role="status"
            aria-busy="true"
            aria-label="loading providers"
            className="flex flex-col"
          >
            {[0, 1, 2, 3].map((row) => (
              <div key={row} className="flex items-center gap-3 px-2 py-2.5">
                <Skeleton className="size-9" />
                <div className="flex min-w-0 flex-1 flex-col gap-1.5">
                  <Skeleton className="h-4 w-32" />
                  <Skeleton className="h-4 w-2/3" />
                </div>
                <Skeleton className="h-8 w-16" />
              </div>
            ))}
          </div>
        ) : registry.error ? (
          <div className="flex flex-col gap-3 rounded-xl bg-surface px-3 py-4 font-sans text-base text-ink-faint sm:text-sm">
            <span>
              {registry.searching
                ? 'Searching the registry…'
                : 'The workers registry is unreachable right now.'}
            </span>
            <div>
              <Button
                type="button"
                variant="secondary"
                ref={registry.trigger}
                aria-busy={registry.searching}
                aria-disabled={registry.searching}
                onClick={registry.searching ? undefined : registry.searchOnce}
              >
                Retry
              </Button>
            </div>
          </div>
        ) : rows.length === 0 ? (
          <div className="rounded-xl bg-surface px-3 py-4 font-sans text-base text-ink-faint sm:text-sm">
            {everythingInstalled
              ? 'Every provider in the registry is already installed.'
              : 'The registry lists no provider workers.'}
          </div>
        ) : (
          providerList
        )}
      </div>
      {flow ? null : (
        <p className="shrink-0 border-t border-edge px-4 py-3 font-inter text-body text-pretty text-ink-faint">
          Adds the provider as a worker in your project. Set its credentials
          once it&apos;s added.
        </p>
      )}
    </div>
  )
}
