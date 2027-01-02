import { useSyncExternalStore } from 'react'
import type { ItemAction } from '../types'
import { withLock } from './open-writes'
import type { Outcome } from './outcome'

interface Writes {
  /** What this window has on its way. */
  busy: ItemAction | null
  /** What became of the last one that ended. */
  last: (Outcome & { id: string }) | null
}

const NONE: Writes = { busy: null, last: null }

// Not in a component: somebody who opens another item while a comment is on
// its way still learns what became of it.
const writes = new Map<string, Writes>()
const listeners = new Set<() => void>()

function change(key: string, next: Partial<Writes>): void {
  writes.set(key, { ...(writes.get(key) ?? NONE), ...next })
  for (const listener of listeners) listener()
}

const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** `key` is `keyOf` the item. */
export function useWrites(key: string): Writes {
  return useSyncExternalStore(subscribe, () => writes.get(key) ?? NONE)
}

export const setLast = (key: string, last: Outcome | null) =>
  change(key, { last: last && { ...last, id: crypto.randomUUID() } })

/**
 * Runs one write of an item at a time: from any tab of it, and from any window
 * of this browser, since they share the drafts. `false` when another one is
 * still on its way; then nothing was done.
 */
export async function alone(
  key: string,
  action: ItemAction,
  work: () => Promise<void>,
): Promise<boolean> {
  if (writes.get(key)?.busy) return false
  change(key, { busy: action })
  try {
    const ran = await withLock(key, async () => {
      await work()
      return true
    })
    return ran === true
  } finally {
    change(key, { busy: null })
  }
}
