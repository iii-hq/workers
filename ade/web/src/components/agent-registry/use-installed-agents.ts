import { useCallback, useEffect, useRef, useState } from 'react'
import {
  type Install,
  type InstalledAgent,
  installedAgents,
  installStatus,
  readRegistry,
  stopInstall,
} from '@/lib/backend/acp-registry'
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import { subscribeObserved } from '@/lib/observe-events'

const BYTES_MS = 700
const FALLBACK_MS = 60_000
const RETRY_MS = 5_000

const FORGOTTEN =
  'The agent worker doesn’t know this install any more. It may have started anew.'

export function isRunning(install: Install): boolean {
  return install.step !== 'done' && install.step !== 'failed'
}

/**
 * The agents a person installed, and the installs that run or failed, also
 * ones another window began. The worker's word counts; this page itself only
 * remembers one that the worker forgot when it started anew, and one that is
 * done until its version is in use. Not `active`: the engine has no worker
 * that installs agents, so nothing is asked.
 */
export function useInstalledAgents(active: boolean) {
  const [agents, setAgents] = useState<InstalledAgent[]>([])
  const [installs, setInstalls] = useState<Record<string, Install>>({})
  const [problem, setProblem] = useState<{ text: string } | null>(null)
  const reads = useRef(0)
  const latest = useRef(installs)
  latest.current = installs

  const put = useCallback((install: Install) => {
    reads.current++
    setInstalls((all) => ({ ...all, [install.id]: install }))
  }, [])
  const drop = useCallback((id: string) => {
    reads.current++
    setInstalls(({ [id]: _, ...rest }) => rest)
  }, [])

  const accept = useCallback(
    (previous: Install, install: Install | null, agents: InstalledAgent[]) => {
      const { id } = previous
      setInstalls((all) => {
        if (all[id] !== previous) return all
        if (!install) {
          return {
            ...all,
            [id]: {
              ...previous,
              step: 'failed',
              problem: FORGOTTEN,
              lost: true,
            },
          }
        }
        const taken =
          install.step === 'done' &&
          !agents.some((agent) => agent.id === id && agent.next)
        if (install.stopped || taken) {
          const { [id]: _, ...rest } = all
          return rest
        }
        return { ...all, [id]: install }
      })
    },
    [],
  )

  /** The agents it read; null when a later read came first. */
  const reload = useCallback(
    async (finished?: Install) => {
      const own = ++reads.current
      const running = Object.values(latest.current).filter(isRunning)
      try {
        const answer = await installedAgents()
        if (own !== reads.current) return null
        setAgents(answer.agents)
        setProblem(null)
        const waits = (id: string) =>
          answer.agents.some((agent) => agent.id === id && agent.next)
        setInstalls((all) => {
          const kept = Object.values(all).filter(
            (i) =>
              (isRunning(i) && i.id !== finished?.id) ||
              i.lost ||
              (i.step === 'done' && waits(i.id)),
          )
          if (finished && waits(finished.id)) kept.push(finished)
          return Object.fromEntries(
            [...kept, ...answer.installs].map((i) => [i.id, i]),
          )
        })
        // Missing from the list can mean done, stopped in another window
        // or forgotten. Only status tells them apart.
        for (const previous of running) {
          if (previous.id === finished?.id) continue
          if (answer.installs.some((i) => i.id === previous.id)) continue
          void installStatus(previous.id).then(
            (install) => {
              if (own === reads.current)
                accept(previous, install, answer.agents)
            },
            () => {},
          )
        }
        return answer.agents
      } catch (error) {
        // The last rows stay.
        if (own === reads.current) setProblem({ text: errText(error) })
        throw error
      }
    },
    [accept],
  )
  const again = useCallback(() => void reload().catch(() => {}), [reload])

  useEffect(() => {
    if (!active) return
    let over = false
    let dispose: (() => void) | undefined
    let offConnection: (() => void) | undefined
    // Steps can arrive out of order. Older workers even return an empty
    // event. The list also has installs begun in another window.
    async function watch() {
      const client = await getIiiClient()
      if (over) return
      let away = false
      offConnection = client.addConnectionStateListener((state) => {
        if (state === 'connected' && away) again()
        away = state !== 'connected'
      })
      const off = await subscribeObserved(
        'acp-client::registry::on-changed',
        {},
        again,
        { client },
      )
      if (over) return off()
      dispose = off
    }
    // No replay: observe first, then read even if observing failed.
    void watch()
      .catch(() => {})
      .then(() => {
        if (!over) again()
      })
    const timer = setInterval(again, FALLBACK_MS)
    return () => {
      over = true
      reads.current++
      clearInterval(timer)
      offConnection?.()
      dispose?.()
    }
  }, [active, again])
  useEffect(() => {
    if (!active || !problem) return
    const timer = setTimeout(again, RETRY_MS)
    return () => clearTimeout(timer)
  }, [active, problem, again])

  // Only for a person who has such agents and looks at them: whether there is
  // another version. The worker asks the registry at most once an hour.
  const some = agents.length > 0
  useEffect(() => {
    if (!active || !some) return
    let over = false
    readRegistry().then(
      () => {
        if (!over) again()
      },
      () => {},
    )
    return () => {
      over = true
    }
  }, [active, some, again])

  // Older workers can update silently while a background tab’s timers sleep.
  const watching = agents.some((agent) => agent.updateByItself)
  useEffect(() => {
    if (!active || !watching) return
    window.addEventListener('focus', again)
    return () => window.removeEventListener('focus', again)
  }, [active, watching, again])

  const downloads = Object.values(installs)
    .filter((install) => install.step === 'downloading')
    .map((install) => install.id)
    .sort()
    .join(' ')
  useEffect(() => {
    if (!active || !downloads) return
    let over = false
    const timers = new Set<ReturnType<typeof setTimeout>>()
    // Only bytes need a clock. A lost answer about one download holds up
    // no other, and an event invalidates a byte count still on its way.
    const tick = (id: string) => {
      const timer = setTimeout(async () => {
        timers.delete(timer)
        const own = reads.current
        const previous = latest.current[id]
        if (previous?.step !== 'downloading') return
        try {
          const install = await installStatus(id)
          if (over) return
          if (own === reads.current) {
            if (install?.step === 'done') await reload(install)
            else accept(previous, install, [])
          }
        } catch {
          // The next look asks again.
        }
        if (!over) tick(id)
      }, BYTES_MS)
      timers.add(timer)
    }
    downloads.split(' ').forEach(tick)
    return () => {
      over = true
      timers.forEach(clearTimeout)
    }
  }, [active, downloads, accept, reload])

  /** The person has read why it failed. */
  const dismiss = useCallback(
    (install: Install) => {
      drop(install.id)
      if (!install.lost)
        stopInstall(install.id, install.fingerprint).catch(() => {})
    },
    [drop],
  )
  return { agents, installs, problem, put, drop, dismiss, reload, again }
}

export type InstalledAgentsStore = ReturnType<typeof useInstalledAgents>
