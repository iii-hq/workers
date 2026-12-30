/**
 * What a person calls a function: the `metadata.title` its worker published
 * ("Skip only the next run"). Read from the engine's function list, and only
 * once a row has nothing better to show than the function's id.
 */
import { useEffect, useSyncExternalStore } from 'react'
import { fetchFunctionsCatalog } from './functions-catalog'

let titles: ReadonlyMap<string, string> = new Map()
/** When an id was last asked about. Its worker may register later, so a row
 *  drawn after a while asks again. */
const asked = new Map<string, number>()
const ASK_AGAIN_MS = 30_000
let reading: Promise<void> | null = null
const listeners = new Set<() => void>()

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

async function readTitles(): Promise<void> {
  const entries = await fetchFunctionsCatalog()
  const next = new Map<string, string>()
  const unclear = new Set<string>()
  for (const { id, title = '' } of entries) {
    // One id in two namespaces, called differently: nobody knows which it is.
    if (next.has(id) && next.get(id) !== title) unclear.add(id)
    next.set(id, title)
  }
  titles = new Map([...next].filter(([id, title]) => title && !unclear.has(id)))
  for (const listener of [...listeners]) listener()
}

function ask(functionId: string): void {
  const now = Date.now()
  if (now - (asked.get(functionId) ?? -Infinity) < ASK_AGAIN_MS) return
  asked.set(functionId, now)
  reading ??= readTitles()
    // The id stays on the row; a later row may ask again.
    .catch(() => asked.clear())
    .finally(() => {
      reading = null
    })
}

/** The function's published title; undefined while unknown or without one. */
export function useFunctionTitle(
  functionId: string,
  wanted: boolean,
): string | undefined {
  const title = useSyncExternalStore(
    subscribe,
    () => titles.get(functionId),
    () => undefined,
  )
  useEffect(() => {
    if (wanted && title === undefined) ask(functionId)
  }, [functionId, wanted, title])
  return wanted ? title : undefined
}

/** Test-only: forget every title and question. */
export function resetFunctionTitlesForTests(): void {
  titles = new Map()
  asked.clear()
  reading = null
}
