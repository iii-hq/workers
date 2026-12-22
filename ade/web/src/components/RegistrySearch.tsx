import { useCallback, useEffect, useRef, useState } from 'react'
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
      setRegistry({ ...loading, searching: mode !== 'automatic' })
      try {
        const workers =
          (!manual && cache ? cached.current : null) ??
          (await fetchRegistryProviders({ signal }))
        if (signal.aborted) return
        if (!manual && cache) cached.current = workers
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
    searchOnce: () => void load(registry.manual ? 'once' : 'retry'),
    recheck: () => void load('automatic'),
  }
}

export function RegistrySearch({
  searchOnce,
  failed,
  disabled,
  searching,
}: {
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
      {!searching ? (
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={disabled}
          onClick={searchOnce}
        >
          Search registry once
        </Button>
      ) : null}
    </div>
  )
}
