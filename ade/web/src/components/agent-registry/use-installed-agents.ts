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

const POLL_MS = 700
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

  const put = useCallback((install: Install) => {
    setInstalls((all) => ({ ...all, [install.id]: install }))
  }, [])
  const drop = useCallback((id: string) => {
    setInstalls(({ [id]: _, ...rest }) => rest)
  }, [])

  /** The agents it read; null when a later read came first. */
  const reload = useCallback(async () => {
    const own = ++reads.current
    try {
      const answer = await installedAgents()
      if (own !== reads.current) return null
      setAgents(answer.agents)
      setProblem(null)
      const waits = (id: string) =>
        answer.agents.some((agent) => agent.id === id && agent.next)
      setInstalls((all) => {
        const kept = Object.values(all).filter(
          (i) => isRunning(i) || i.lost || (i.step === 'done' && waits(i.id)),
        )
        return Object.fromEntries(
          [...kept, ...answer.installs].map((i) => [i.id, i]),
        )
      })
      return answer.agents
    } catch (error) {
      // The last rows stay.
      if (own === reads.current) setProblem({ text: errText(error) })
      throw error
    }
  }, [])
  const again = useCallback(() => void reload().catch(() => {}), [reload])
  useEffect(() => {
    if (active) again()
  }, [active, again])
  useEffect(() => {
    if (!problem) return
    const timer = setTimeout(again, RETRY_MS)
    return () => clearTimeout(timer)
  }, [problem, again])

  // Only for a person who has such agents and looks at them: whether there is
  // another version. The worker asks the registry at most once an hour.
  const some = agents.length > 0
  useEffect(() => {
    if (some) readRegistry().then(again, () => {})
  }, [some, again])

  // The worker may have taken a new version while Settings was in the background.
  const watching = agents.some((agent) => agent.updateByItself)
  useEffect(() => {
    if (!active || !watching) return
    window.addEventListener('focus', again)
    return () => window.removeEventListener('focus', again)
  }, [active, watching, again])

  const running = Object.values(installs)
    .filter(isRunning)
    .map((install) => install.id)
    .sort()
    .join(' ')
  useEffect(() => {
    if (!running) return
    let over = false
    const timers = new Set<ReturnType<typeof setTimeout>>()
    const look = async (id: string) => {
      try {
        const install = await installStatus(id)
        if (over) return
        if (!install) {
          setInstalls((all) =>
            all[id]
              ? {
                  ...all,
                  [id]: {
                    ...all[id],
                    step: 'failed',
                    problem: FORGOTTEN,
                    lost: true,
                  },
                }
              : all,
          )
        } else if (install.step === 'done') {
          // First the version it brought. A read that fails is tried again.
          const agents = await reload()
          if (over || !agents) return
          // Else another window took it already, or removed it.
          if (agents.some((agent) => agent.id === id && agent.next))
            put(install)
          else drop(id)
        } else if (install.stopped) drop(id)
        else put(install)
      } catch {
        // A lost answer: the next look asks again.
      }
    }
    // Each on its own: a lost answer about one holds up no other.
    const follow = (id: string) => {
      const timer = setTimeout(async () => {
        timers.delete(timer)
        await look(id)
        if (!over) follow(id)
      }, POLL_MS)
      timers.add(timer)
    }
    running.split(' ').forEach(follow)
    return () => {
      over = true
      timers.forEach(clearTimeout)
    }
  }, [running, put, drop, reload])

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
