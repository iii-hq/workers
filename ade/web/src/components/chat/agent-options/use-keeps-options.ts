import { useCallback, useEffect, useSyncExternalStore } from 'react'

/** The harnesses whose agents kept their options themselves since the page opened. */
const keepers = new Set<string>()
const listeners = new Set<() => void>()

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => void listeners.delete(listener)
}

/**
 * Whether the harness's agent keeps its options itself. It still does while
 * its worker restarts and its functions are gone, also in a chat opened just
 * then: a click may not land in the chat, where nobody would read it.
 */
export function useKeepsOptions(harness: string, answers: boolean): boolean {
  const known = useCallback(() => keepers.has(harness), [harness])
  const kept = useSyncExternalStore(subscribe, known, known)
  useEffect(() => {
    if (!answers || keepers.has(harness)) return
    keepers.add(harness)
    for (const listener of [...listeners]) listener()
  }, [answers, harness])
  return answers || kept
}

/** The same for a chat that isn't open: `answering` are those that say so now. */
export function keepsOptions(
  harness: string,
  answering: readonly string[],
): boolean {
  return answering.includes(harness) || keepers.has(harness)
}
