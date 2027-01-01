import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { isMissingFunction } from '../lib/api'
import { whenWorkersChange } from '../lib/arrivals'
import { type Listed, type Model, ON_REMOTE_CHANGED, RemoteApi } from './api'

export interface Remote {
  api: RemoteApi
  /** The `devices` worker answers. */
  installed: boolean
  listed: Listed
  /** What can be opened, of the sources that answered. */
  models: Model[]
  /** Why a source has nothing to say, by its id. */
  problems: Record<string, string>
  /** The sources are being asked what they have. */
  asking: boolean
  error: string | null
  refresh: () => void
  /** Ask the sources again what they have. */
  askAgain: () => void
}

const NOTHING: Listed = { sources: [], devices: [], coming: [] }

/** Devices of other computers, live. Without the `devices` worker: nothing, and nobody is asked. */
export function useRemote(host: Host): Remote {
  const api = useMemo(() => new RemoteApi(host.iii), [host])
  const { data, error, refresh } = useWorkerLive<Listed | null>({
    iii: host.iii,
    sources: [{ function_id: ON_REMOTE_CHANGED }],
    fetch: () =>
      api.list().catch((err) => {
        if (isMissingFunction(err)) return null
        throw err
      }),
    handlerId: 'iii::device-ui::remote',
  })
  useEffect(() => whenWorkersChange(host, 'remote-worker', refresh), [host, refresh])

  const [models, setModels] = useState<Model[]>([])
  const [problems, setProblems] = useState<Record<string, string>>({})
  const [asking, setAsking] = useState(false)
  const question = useRef(0)
  // The sources as they are in the settings: a change of one is a reason to ask.
  const known = data ? JSON.stringify(data.sources.map((s) => [s.id, s.name, s.problem, s.reconnecting])) : ''

  const askAgain = useCallback(() => {
    const mine = ++question.current
    if (!known || known === '[]') {
      setModels([])
      setProblems({})
      setAsking(false)
      return
    }
    setAsking(true)
    api.models().then(
      (answer) => {
        if (mine !== question.current) return
        setModels(answer.models)
        setProblems(Object.fromEntries(answer.problems.map(({ source, why }) => [source, why])))
        setAsking(false)
      },
      (err) => {
        if (mine !== question.current) return
        setProblems({ '': errorMessage(err) })
        setAsking(false)
      },
    )
  }, [api, known])
  useEffect(() => askAgain(), [askAgain])

  return {
    api,
    installed: Boolean(data),
    listed: data ?? NOTHING,
    models,
    problems,
    asking,
    error,
    refresh,
    askAgain,
  }
}
