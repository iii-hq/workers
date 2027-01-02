import { useEffect, useState } from 'react'
import { onEngineReturned } from '@/lib/engine-return'
import { type FunctionEntry, STATIC_FUNCTIONS } from '@/lib/functions'
import { fetchFunctionsCatalog } from '@/lib/functions-catalog'

/**
 * Populate `@` mention autocomplete from `engine::functions::list`
 * when the real backend is active; mock / playground uses `STATIC_FUNCTIONS`.
 */
export function useFunctionsCatalog(backendId: string): {
  functionEntries: FunctionEntry[]
} {
  const [functionEntries, setFunctionEntries] = useState<FunctionEntry[]>(() =>
    backendId === 'real' ? [] : STATIC_FUNCTIONS,
  )

  useEffect(() => {
    if (backendId !== 'real') {
      setFunctionEntries(STATIC_FUNCTIONS)
      return
    }

    let cancelled = false
    setFunctionEntries([])

    const read = (onError: () => void) =>
      fetchFunctionsCatalog().then(
        (rows) => {
          if (!cancelled) setFunctionEntries(rows)
        },
        () => {
          if (!cancelled) onError()
        },
      )
    void read(() => setFunctionEntries([]))
    // Workers may have come and gone while the connection was away.
    const offReturned = onEngineReturned(() => void read(() => {}))

    return () => {
      cancelled = true
      offReturned()
    }
  }, [backendId])

  return { functionEntries }
}
