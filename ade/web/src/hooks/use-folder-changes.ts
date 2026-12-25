/**
 * A tick that moves when the files or the repository of any of `dirs`
 * change, pushed by the ide worker: `shell::on-changed` (its system-level
 * watch of the folder's files, gitignored paths left out) and
 * `shell::on-git-changed` (HEAD, the index, refs). A burst (an agent's
 * batch of writes, a build) is one tick after it settles.
 *
 * Views that list what git reports (the Context panel's Changes) re-read on
 * the tick, so a file created or edited shows while the view is open, not
 * only on the next turn or window focus.
 */
import { useEffect, useState } from 'react'
import { onEngineReturned } from '@/lib/engine-return'
import { subscribeObserved } from '@/lib/observe-events'

export const FOLDER_SOURCES = [
  'shell::on-changed',
  'shell::on-git-changed',
] as const
export const FOLDER_SETTLE_MS = 300

export function useFolderChanges(
  dirs: readonly string[],
  enabled: boolean,
): number {
  const [tick, setTick] = useState(0)
  const key = dirs.join('\0')
  // biome-ignore lint/correctness/useExhaustiveDependencies: key stands for dirs
  useEffect(() => {
    if (!enabled || dirs.length === 0) return
    let cancelled = false
    let settle: ReturnType<typeof setTimeout> | null = null
    const offs: Array<() => void> = []
    offs.push(onEngineReturned(() => note(undefined)))
    const note = (event: { ignored?: boolean } | undefined) => {
      // Ignored paths never change what `git status` reports.
      if (cancelled || event?.ignored === true || settle !== null) return
      settle = setTimeout(() => {
        settle = null
        if (!cancelled) setTick((value) => value + 1)
      }, FOLDER_SETTLE_MS)
    }
    for (const source of FOLDER_SOURCES) {
      for (const dir of dirs) {
        subscribeObserved<{ ignored?: boolean }>(
          source,
          { args: { path: dir } },
          note,
          { handler: 'iii::console::folder-changes' },
        )
          .then((off) => {
            if (cancelled) off()
            else offs.push(off)
          })
          // No observer on this client: turn ends and focus still re-read.
          .catch(() => {})
      }
    }
    return () => {
      cancelled = true
      if (settle !== null) clearTimeout(settle)
      for (const off of offs) off()
    }
  }, [enabled, key])
  return tick
}
