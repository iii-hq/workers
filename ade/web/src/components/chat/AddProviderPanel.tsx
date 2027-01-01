import {
  Check,
  CircleAlert,
  LoaderCircle,
  Plus,
  RefreshCw,
} from '@iii-workers/icons'
import {
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useState,
} from 'react'
import {
  RegistrySearch,
  useRegistryProviders,
} from '@/components/RegistrySearch'
import { Button } from '@/components/shadcn/button'
import { Skeleton } from '@/components/ui/Skeleton'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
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
      className="flex size-9 shrink-0 items-center justify-center rounded-lg border border-edge bg-card"
    >
      {providerLogo(providerId, iconSvg) ? (
        <ProviderIcon
          iconSvg={iconSvg}
          providerId={providerId}
          label={label}
          className="size-5"
        />
      ) : (
        <span className="font-inter text-sm font-semibold text-ink-faint">
          {providerInitial(label)}
        </span>
      )}
    </span>
  )
}

/**
 * After Add, how long the panel waits for the new provider to register
 * before it stops holding the dialog: it opens the provider's settings the
 * moment it appears; past this the row offers Configure instead.
 */
export const AUTO_CONFIGURE_TIMEOUT_MS = 5_000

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
   * Search results mode (the Models dialog's search): only providers whose
   * name or worker name has every word, under an "Available to add" heading,
   * with no footnote, scroll area or empty and loading states; nothing renders
   * when nothing matches.
   */
  query?: string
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
  onMatchCount,
  onBusyChange,
  disabled,
  className,
}: AddProviderPanelProps) {
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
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
  const searchMode = query !== undefined
  const words = (query ?? '').trim().toLowerCase().split(/\s+/).filter(Boolean)
  const shownRows = searchMode
    ? rows.filter((row) => {
        const haystack = `${row.label} ${row.worker.name}`.toLowerCase()
        return (
          words.length > 0 && words.every((word) => haystack.includes(word))
        )
      })
    : rows
  // Unknown until a read succeeds: a failed read is not "no providers".
  const matchCount =
    registry.workers === null || registry.error
      ? null
      : searchMode
        ? shownRows.length
        : rows.length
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
      <RefreshCw aria-hidden data-icon="inline-start" />
    ) : icon === 'spin' ? (
      <LoaderCircle
        aria-hidden
        data-icon="inline-start"
        className="iii-ui-spin"
      />
    ) : icon === 'check' ? (
      <Check aria-hidden data-icon="inline-start" />
    ) : icon === 'add' ? (
      <Plus aria-hidden data-icon="inline-start" className="text-ink-faint" />
    ) : null

  /** One provider: its mark, what it is, and the one thing to do with it. */
  const renderRow = (row: (typeof rows)[number]) => {
    const { worker, providerId, iconSvg, add, label } = row
    const action = actionFor(row)
    return (
      <li
        key={worker.name}
        data-registry-provider={worker.name}
        className={cn(
          'flex min-w-0 gap-3 py-2.5',
          searchMode ? 'items-center' : 'items-start',
        )}
      >
        <ProviderTile iconSvg={iconSvg} providerId={providerId} label={label} />
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <div className="flex min-w-0 items-baseline gap-2">
            <h3 className="max-w-full shrink-0 truncate text-base leading-5 font-medium text-ink sm:text-sm">
              {label}
            </h3>
            {searchMode ? null : (
              <span className="hidden min-w-0 truncate font-mono text-xs text-ink-faint sm:inline">
                {worker.name}
                {worker.version ? `@${worker.version}` : ''}
              </span>
            )}
          </div>
          {searchMode ? (
            <p className="text-body text-ink-faint">
              {row.installed ? 'Installed' : 'Not installed'}
            </p>
          ) : worker.description ? (
            <p className="line-clamp-2 text-body text-pretty text-ink-faint">
              {worker.description}
            </p>
          ) : null}
          {add?.kind === 'failed' ? (
            <p
              role="alert"
              className="mt-1 flex items-start gap-1.5 text-body wrap-anywhere text-alert"
            >
              <CircleAlert className="mt-0.5 size-4 shrink-0" aria-hidden />
              <span className="min-w-0">{add.error}</span>
            </p>
          ) : null}
        </div>
        {/* One width for every state, so Add → Adding → Configure never moves
            the row. */}
        <Button
          type="button"
          variant="secondary"
          size={phone ? 'touch' : 'lg'}
          aria-label={action.ariaLabel}
          aria-busy={action.pending || undefined}
          // The row being added is never disabled: a disabled button drops
          // the focus, and the menu's focus trap then jumped to the list's
          // last button. Pending, a click does nothing; every other row
          // waits disabled.
          disabled={action.inert && !action.keepsFocus}
          aria-disabled={action.inert || undefined}
          onClick={() => {
            if (!action.inert) action.run()
          }}
          className={searchMode ? 'w-36' : 'w-28'}
        >
          {actionIcon(action.icon)}
          {action.label}
        </Button>
      </li>
    )
  }

  const providerList = (
    <ul
      // biome-ignore lint/a11y/noRedundantRoles: keep list semantics when CSS resets remove markers.
      role="list"
      aria-label="providers in the workers registry"
      className={cn(
        'flex flex-col',
        searchMode &&
          'col-span-full mt-2 border-t border-edge pt-1 max-sm:mx-3',
      )}
    >
      {shownRows.map(renderRow)}
    </ul>
  )

  if (registry.manualReason) {
    return (
      <div
        className={cn(
          'min-w-0',
          searchMode ? 'col-span-full' : 'min-h-0 flex-1 overflow-y-auto',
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
        {shownRows.length > 0 ? (
          <div className={searchMode ? undefined : 'px-4 sm:px-6'}>
            {providerList}
          </div>
        ) : null}
      </div>
    )
  }

  if (searchMode && registry.error && words.length > 0) {
    return (
      <section
        aria-label="providers to add"
        className={cn('col-span-full min-w-0 max-sm:px-3', className)}
      >
        <h3 className="flex h-10 items-center text-sm text-ink-faint">
          Providers to add
        </h3>
        <div
          role="alert"
          className="flex items-center justify-between gap-3 text-sm text-ink-faint"
        >
          <span>
            {registry.searching
              ? 'Searching the registry…'
              : 'The workers registry is unreachable.'}
          </span>
          <Button
            variant="secondary"
            size={phone ? 'touch' : 'lg'}
            ref={registry.trigger}
            aria-busy={registry.searching}
            aria-disabled={registry.searching}
            onClick={registry.searching ? undefined : registry.searchOnce}
          >
            Retry
          </Button>
        </div>
      </section>
    )
  }

  if (searchMode) {
    // `contents`: the matches follow the library's own, in its grid.
    return (
      <div className={cn('contents', className)}>
        {registry.result}
        {shownRows.length > 0 ? providerList : null}
      </div>
    )
  }

  return (
    <div className={cn('flex min-h-0 flex-1 flex-col font-inter', className)}>
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 py-1 sm:px-6">
        {registry.result}
        {registry.workers === null ? (
          <div
            role="status"
            aria-busy="true"
            aria-label="loading providers"
            className="flex flex-col"
          >
            {[0, 1, 2, 3].map((row) => (
              <div key={row} className="flex items-start gap-3 py-2.5">
                <Skeleton className="size-9" />
                <div className="flex min-w-0 flex-1 flex-col gap-2 pt-1">
                  <Skeleton className="h-3.5 w-28" />
                  <Skeleton className="h-3 w-4/5" />
                </div>
                <Skeleton className="h-11 w-28 sm:h-9" />
              </div>
            ))}
          </div>
        ) : registry.error ? (
          <Empty
            action={
              <Button
                type="button"
                variant="secondary"
                size={phone ? 'touch' : 'lg'}
                ref={registry.trigger}
                aria-busy={registry.searching}
                aria-disabled={registry.searching}
                onClick={registry.searching ? undefined : registry.searchOnce}
              >
                Retry
              </Button>
            }
          >
            {registry.searching
              ? 'Searching the registry…'
              : 'The workers registry is unreachable right now.'}
          </Empty>
        ) : rows.length === 0 ? (
          <Empty>
            {everythingInstalled
              ? 'Every provider in the registry is already installed.'
              : 'The registry lists no provider workers.'}
          </Empty>
        ) : (
          providerList
        )}
      </div>
      <p className="shrink-0 border-t border-edge px-4 py-3 text-body text-pretty text-ink-faint sm:px-6">
        Adds the provider as a worker in your project. Set its credentials once
        it&apos;s added.
      </p>
    </div>
  )
}

/** In place of the list: why there is none, and the way on when there is one. */
function Empty({
  children,
  action,
}: {
  children: ReactNode
  action?: ReactNode
}) {
  return (
    <div className="flex flex-col items-center gap-4 px-4 py-12 text-center text-sm text-pretty text-ink-faint">
      <p role="status">{children}</p>
      {action}
    </div>
  )
}
