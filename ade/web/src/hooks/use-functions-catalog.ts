import { useEffect, useSyncExternalStore } from 'react'
import { type FunctionEntry, STATIC_FUNCTIONS } from '@/lib/functions'
import { fetchFunctionsCatalog } from '@/lib/functions-catalog'

const NONE: FunctionEntry[] = []

let entries: FunctionEntry[] = NONE
/** The first read is under way: what is known is not nothing, but unknown. */
let loading = false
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
const getLoading = () => loading

function emit(): void {
  for (const listener of [...listeners]) listener()
}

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
 * workers, so call this when somebody opens the list, not when a page does. A
 * failed read keeps the last answer.
 */
export async function loadFunctionsCatalog(): Promise<void> {
  if (followers === 0) return
  if (entries === NONE && !loading) {
    loading = true
    emit()
  }
  try {
    const next = await fetchFunctionsCatalog()
    if (!same(entries, next)) entries = next
  } catch {
    // keep the last known answer
  }
  loading = false
  emit()
}

/** Whether the functions are being read for the first time. */
export function useFunctionsLoading(): boolean {
  return useSyncExternalStore(subscribe, getLoading, getLoading)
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
