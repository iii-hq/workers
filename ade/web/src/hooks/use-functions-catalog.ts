import { useEffect, useSyncExternalStore } from 'react'
import { type FunctionEntry, STATIC_FUNCTIONS } from '@/lib/functions'
import { fetchFunctionsCatalog } from '@/lib/functions-catalog'

const NONE: FunctionEntry[] = []

let entries: FunctionEntry[] = NONE
/** Nothing is known yet and a read is under way. */
let loading = false
/** The newest read: only it says when loading is over. */
let newest = 0
/** A read that takes longer than this no longer holds anybody up. */
const LOADING_MAX_MS = 5_000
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
  const read = ++newest
  const loaded = () => {
    if (read !== newest) return
    loading = false
    emit()
  }
  loading = entries === NONE
  emit()
  const timer = setTimeout(loaded, LOADING_MAX_MS)
  try {
    const next = await fetchFunctionsCatalog()
    if (!same(entries, next)) {
      entries = next
      emit()
    }
  } catch {
    // keep the last known answer
  }
  clearTimeout(timer)
  loaded()
}

/** Whether the functions are being read and none is known yet. */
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
