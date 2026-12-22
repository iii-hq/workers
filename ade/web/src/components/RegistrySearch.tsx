import {
  type Ref,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import { automaticRegistrySearch } from '@/lib/registry-search'
import {
  fetchRegistryProviders,
  type RegistryWorker,
} from '@/lib/workers-registry'

type Registry = {
  workers: RegistryWorker[] | null
  error: boolean
  manual: boolean
  searching: boolean
}

const loading: Registry = {
  workers: null,
  error: false,
  manual: false,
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
        const enabled = await automaticRegistrySearch()
        if (signal.aborted) return
        if (!enabled) {
          cached.current = null
          setRegistry({ ...loading, manual: true })
          return
        }
      }
      // Keep the same button through the request, including a failed retry.
      setRegistry((previous) => ({
        ...previous,
        searching: mode !== 'automatic' || previous.manual,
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
          setRegistry({ ...loading, workers: [], error: true, manual })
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
      <RegistryResult
        empty={!registry.workers?.length}
        dismiss={() => setAnnounce(false)}
      />
    ) : null,
    searchOnce: () => void load(registry.manual ? 'once' : 'retry'),
    recheck: () => void load('automatic'),
  }
}

// Enter on the wizard background runs the step's primary action. Keep it
// on the result until the user tabs to a choice, even for an empty list.
function RegistryResult({
  empty,
  dismiss,
}: {
  empty: boolean
  dismiss: () => void
}) {
  const status = useRef<HTMLParagraphElement>(null)
  useLayoutEffect(() => {
    status.current?.focus()
  }, [])
  return (
    <p
      ref={status}
      role="status"
      tabIndex={-1}
      onBlur={dismiss}
      onKeyDown={(event) => {
        if (event.key === 'Enter') event.stopPropagation()
      }}
      className="col-span-full rounded-md px-3 py-2 text-sm text-ink-faint"
    >
      {empty ? 'No providers in the registry.' : 'Provider list loaded.'}
    </p>
  )
}

export function RegistrySearch({
  trigger,
  searchOnce,
  failed,
  disabled,
  searching,
}: {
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
            : 'Registry search is off.'}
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
