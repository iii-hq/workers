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
}

const loading: Registry = { workers: null, error: false, manual: false }

/** Check the setting on each opening. A manual search is scoped to the
 * current view and never changes the preference or the automatic cache. */
export function useRegistryProviders({
  active = true,
  provided,
  cache = false,
}: {
  active?: boolean
  provided?: RegistryWorker[] | null
  cache?: boolean
} = {}) {
  const [registry, setRegistry] = useState<Registry>(loading)
  const current = useRef<AbortController | null>(null)
  const cached = useRef<RegistryWorker[] | null>(null)
  const load = useCallback(
    async (manual: boolean) => {
      current.current?.abort()
      const controller = new AbortController()
      current.current = controller
      const { signal } = controller
      setRegistry(loading)
      if (!manual) {
        const enabled = await automaticRegistrySearch()
        if (signal.aborted) return
        if (!enabled) {
          cached.current = null
          setRegistry({ ...loading, manual: true })
          return
        }
      }
      try {
        const workers =
          (!manual && cache ? cached.current : null) ??
          (await fetchRegistryProviders({ signal }))
        if (signal.aborted) return
        if (!manual && cache) cached.current = workers
        setRegistry({ workers, error: false, manual: false })
      } catch {
        if (!signal.aborted) setRegistry({ workers: [], error: true, manual })
      }
    },
    [cache],
  )
  useEffect(() => {
    if (!active || provided !== undefined) {
      setRegistry({ ...loading, workers: provided ?? null })
      return
    }
    void load(false)
    return () => current.current?.abort()
  }, [active, provided, load])
  return { ...registry, searchOnce: () => void load(true) }
}

export function RegistrySearch({
  searchOnce,
  failed,
  disabled,
}: {
  searchOnce: () => void
  failed: boolean
  disabled?: boolean
}) {
  return (
    <div className="flex items-center justify-between gap-2 px-3 py-2 text-sm text-ink-faint">
      <span role="status">
        {failed
          ? 'The workers registry is unreachable.'
          : 'Registry search is off.'}
      </span>
      <Button
        type="button"
        variant="outline"
        size="sm"
        disabled={disabled}
        onClick={searchOnce}
      >
        Search registry once
      </Button>
    </div>
  )
}
