import { useEffect, useSyncExternalStore } from 'react'
import { type FunctionEntry, STATIC_FUNCTIONS } from '@/lib/functions'
import { fetchFunctionsCatalog } from '@/lib/functions-catalog'

const NONE: FunctionEntry[] = []

let entries: FunctionEntry[] = NONE
/** Surfaces on the real engine: without one, nothing is read. */
let followers = 0
const listeners = new Set<() => void>()

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

const getEntries = () => entries

function same(a: FunctionEntry[], b: FunctionEntry[]): boolean {
  return (
    a.length === b.length &&
    a.every(
      ({ id, description }, i) =>
        id === b[i].id && description === b[i].description,
    )
  )
}

/**
 * Read every function the engine lists, for whoever follows them with
 * `useFunctionsCatalog`. The answer is megabytes on an engine with many
 * workers, so call this when somebody opens the list, not when a page does.
 * It asks nothing while the functions are unchanged; a failed read keeps the
 * last answer.
 */
export async function loadFunctionsCatalog(): Promise<void> {
  if (followers === 0) return
  try {
    const next = await fetchFunctionsCatalog()
    if (same(entries, next)) return
    entries = next
    for (const listener of [...listeners]) listener()
  } catch {
    // keep the last known answer
  }
}

/**
 * The functions for `@` mention autocomplete, as last read by
 * `loadFunctionsCatalog` when the real backend is active; mock / playground
 * uses `STATIC_FUNCTIONS`.
 */
export function useFunctionsCatalog(backendId: string): {
  functionEntries: FunctionEntry[]
} {
  const real = backendId === 'real'
  const known = useSyncExternalStore(subscribe, getEntries, getEntries)
  useEffect(() => {
    if (!real) return
    followers++
    return () => {
      followers--
    }
  }, [real])
  return { functionEntries: real ? known : STATIC_FUNCTIONS }
}
