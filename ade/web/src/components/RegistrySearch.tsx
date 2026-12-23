import {
  type Ref,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import {
  type ManualSearchReason,
  readRegistrySearch,
} from '@/lib/registry-search'
import {
  fetchRegistryProviders,
  type RegistryWorker,
} from '@/lib/workers-registry'

type Registry = {
  workers: RegistryWorker[] | null
  error: boolean
  manualReason: ManualSearchReason | null
  searching: boolean
}

const loading: Registry = {
  workers: null,
  error: false,
  manualReason: null,
  searching: false,
}

/** Check the setting on each opening. A manual search is scoped to the
 * current view and never changes the preference or the automatic cache. */
export function useRegistryProviders({
  active = true,
  provided,
  cache = false,
  onManualResult,
}: {
  active?: boolean
  provided?: RegistryWorker[] | null
  cache?: boolean
  onManualResult?: (workers: RegistryWorker[]) => void
} = {}) {
  const [registry, setRegistry] = useState<Registry>({
    ...loading,
    workers: provided ?? null,
  })
  const trigger = useRef<HTMLButtonElement>(null)
  const [announce, setAnnounce] = useState(false)
  const current = useRef<AbortController | null>(null)
  const cached = useRef<RegistryWorker[] | null>(null)
  const load = useCallback(
    async (mode: 'automatic' | 'once' | 'retry') => {
      const manual = mode === 'once'
      current.current?.abort()
      const controller = new AbortController()
      current.current = controller
      const { signal } = controller
      if (mode === 'automatic') {
        // Keep the focused button in place while onboarding rechecks the setting.
        const setting = await readRegistrySearch()
        if (signal.aborted) return
        if (setting !== 'automatic') {
          cached.current = null
          setRegistry({ ...loading, manualReason: setting })
          return
        }
      }
      // Keep the same button through the request, including a failed retry.
      setRegistry((previous) => ({
        ...previous,
        searching: mode !== 'automatic' || previous.manualReason !== null,
      }))
      try {
        const workers =
          (!manual && cache ? cached.current : null) ??
          (await fetchRegistryProviders({ signal }))
        if (signal.aborted) return
        if (!manual && cache) cached.current = workers
        // Do not steal focus if the user moved on while the request ran.
        setAnnounce(
          trigger.current !== null &&
            trigger.current === document.activeElement,
        )
        if (manual) onManualResult?.(workers)
        setRegistry({ ...loading, workers })
      } catch {
        if (!signal.aborted)
          setRegistry((previous) => ({
            ...loading,
            workers: [],
            error: true,
            manualReason: manual ? previous.manualReason : null,
          }))
      }
    },
    [cache, onManualResult],
  )
  useEffect(() => {
    if (!active || provided !== undefined) {
      setRegistry({ ...loading, workers: provided ?? null })
      return
    }
    void load('automatic')
    return () => current.current?.abort()
  }, [active, provided, load])
  return {
    ...registry,
    trigger,
    result: announce ? (
      <RegistryResult empty={!registry.workers?.length} />
    ) : null,
    searchOnce: () => void load(registry.manualReason ? 'once' : 'retry'),
    recheck: () => void load('automatic'),
  }
}

// Enter on the wizard background runs the step's primary action. Keep it
// on the result until the user tabs to a choice, even for an empty list.
// Keep the line on blur. Removing it on pointer down moves the rows
// before the click lands.
function RegistryResult({ empty }: { empty: boolean }) {
  const status = useRef<HTMLParagraphElement>(null)
  useLayoutEffect(() => {
    status.current?.focus()
  }, [])
  return (
    <p
      ref={status}
      role="status"
      tabIndex={-1}
      onKeyDown={(event) => {
        if (event.key === 'Enter') event.stopPropagation()
      }}
      className="col-span-full rounded-md px-3 py-2 text-sm text-ink-faint"
    >
      {empty ? 'No providers in the registry.' : 'Provider list loaded.'}
    </p>
  )
}

const messages: Record<ManualSearchReason, string> = {
  disabled: 'Registry search is off.',
  missing: 'No Directory settings found. Check that III Directory is running.',
  ambiguous:
    'Multiple Directory configurations found. Check for duplicates in Settings.',
  invalid:
    'Invalid Directory setting. Turn “Include installable workers” on or off in Settings.',
  timeout:
    'Directory settings timed out. Check the engine connection and reopen this view.',
  unreadable:
    'Could not read Directory settings. Check the engine connection and reopen this view.',
}

export function RegistrySearch({
  reason,
  trigger,
  searchOnce,
  failed,
  disabled,
  searching,
}: {
  reason: ManualSearchReason | null
  trigger?: Ref<HTMLButtonElement>
  searchOnce: () => void
  failed: boolean
  disabled?: boolean
  searching?: boolean
}) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-2 px-3 py-2 text-sm text-ink-faint">
      <span role="status">
        {searching
          ? 'Searching the registry…'
          : failed
            ? 'The workers registry is unreachable.'
            : reason && messages[reason]}
      </span>
      <Button
        ref={trigger}
        aria-busy={searching}
        aria-disabled={searching || disabled}
        type="button"
        variant="outline"
        size="sm"
        disabled={disabled}
        onClick={searching ? undefined : searchOnce}
      >
        Search registry once
      </Button>
    </div>
  )
}
