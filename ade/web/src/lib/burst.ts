/** Quiet for this long, and what was heard of is shown. */
const QUIET_MS = 30
/** Shown after this at the latest, however much more comes in. */
const AT_MOST_MS = 300

/**
 * Runs what comes in quick succession together, each function once. A change to
 * a big group is one event for each member, and the list is worked out once.
 */
export function createBurst(): (run: () => void) => void {
  const waiting = new Set<() => void>()
  let timer: ReturnType<typeof setTimeout> | undefined
  let latest = 0
  return (run) => {
    const now = performance.now()
    if (waiting.size === 0) latest = now + AT_MOST_MS
    waiting.add(run)
    clearTimeout(timer)
    timer = setTimeout(
      () => {
        const runs = [...waiting]
        waiting.clear()
        for (const each of runs) each()
      },
      Math.max(0, Math.min(QUIET_MS, latest - now)),
    )
  }
}
