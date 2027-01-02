import { createContext, useEffect, useSyncExternalStore } from 'react'
import { useAppearance } from '@/lib/appearance-prefs'
import { mayContainMath } from './may-contain-math'

/** Whether replies show what was written: beside a decision, where a formula
 *  could hide some of it. */
export const RepliesAsWrittenContext = createContext(false)

/** What reads and draws formulas. Only its type is in the main bundle. */
export type MathChunk = typeof import('./chunk')

let loaded: MathChunk | null = null
let loading = false
const listeners = new Set<() => void>()

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

const current = () => loaded

function loadMath(): void {
  if (loading) return
  loading = true
  void import('./chunk')
    .then(async (chunk) => {
      // With its letters there, a formula has its width from the start.
      await chunk.fontsReady()
      loaded = chunk
      for (const listener of listeners) listener()
    })
    .catch(() => {
      // The text stays as it is; the next one with a formula tries again.
      loading = false
    })
}

export function useLoadedMath(): MathChunk | null {
  return useSyncExternalStore(subscribe, current, current)
}

/**
 * What reads the formulas in `text`; null where they aren't asked for, while
 * this device has them off, for a text without one, and until it is loaded.
 */
export function useMath(text: string, asked: boolean): MathChunk | null {
  const [{ math }] = useAppearance()
  const wanted = asked && math && mayContainMath(text)
  const chunk = useLoadedMath()
  useEffect(() => {
    if (wanted) loadMath()
  }, [wanted])
  return wanted ? chunk : null
}
