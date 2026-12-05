// The workers that keep restarting in an environment's first 10 minutes, as its page watches them (`useWatch`),
// for the sidebar's line ("Live, search restarting") without reading iii cloud a second time.
import { useSyncExternalStore } from 'react'

const restarting = new Map<string, string[]>()
const listeners = new Set<() => void>()

export function setRestarting(envId: string, names: string[]) {
  const before = restarting.get(envId) ?? []
  if (before.join() === names.join()) return
  if (names.length) restarting.set(envId, names)
  else restarting.delete(envId)
  for (const l of listeners) l()
}

const subscribe = (l: () => void) => {
  listeners.add(l)
  return () => listeners.delete(l)
}
const NONE: string[] = []

export const useRestarting = (envId: string): string[] =>
  useSyncExternalStore(subscribe, () => restarting.get(envId) ?? NONE)
