import { useSyncExternalStore } from 'react'
import { type CloudComputer, cloud } from '@/lib/cloud'
import type { SavedEngine } from '@/lib/engines'

/**
 * Saved iii Cloud engines whose computer was deleted in iii Cloud. The
 * saved list lives in this browser and never hears of a delete, so the
 * list checks the cloud when it shows, and a switch that finds no computer
 * marks it too. Kept for this page only: a reload checks again.
 */
let gone: ReadonlySet<string> = new Set()
const listeners = new Set<() => void>()

function publish(next: ReadonlySet<string>) {
  gone = next
  for (const listener of [...listeners]) listener()
}

export function markComputerGone(engineId: string) {
  if (gone.has(engineId)) return
  publish(new Set([...gone, engineId]))
}

export function useGoneEngines(): ReadonlySet<string> {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => gone,
    () => gone,
  )
}

/**
 * The saved cloud engines whose computer is no longer in its team's list.
 * A team that can't be read (signed out, offline, no longer a member) says
 * nothing about its computers, so none of them is counted.
 */
export async function findGoneComputers(
  saved: readonly SavedEngine[],
  list: (team: string) => Promise<CloudComputer[]> = cloud.computers,
): Promise<string[]> {
  const byTeam = new Map<string, SavedEngine[]>()
  for (const engine of saved) {
    if (!engine.cloud) continue
    byTeam.set(engine.cloud.team, [
      ...(byTeam.get(engine.cloud.team) ?? []),
      engine,
    ])
  }
  const found = await Promise.all(
    [...byTeam].map(async ([team, engines]) => {
      try {
        const ids = new Set((await list(team)).map((c) => c.id))
        return engines
          .filter((e) => e.cloud && !ids.has(e.cloud.computer))
          .map((e) => e.id)
      } catch {
        return []
      }
    }),
  )
  return found.flat()
}

/** Test seam. */
export function __resetGoneForTests() {
  publish(new Set())
}
