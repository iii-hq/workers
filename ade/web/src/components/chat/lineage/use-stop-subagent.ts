import { useCallback, useEffect, useMemo, useState } from 'react'
import { stopTurn } from '@/lib/backend/harness-send'
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import type {
  ThreadRelationshipGraph,
  ThreadShell,
} from './threadRelationships'

/** Whether a sub-agent has a turn to stop. One that asked has ended its own. */
export function canStop({
  status,
  conversation,
}: Pick<ThreadShell, 'status' | 'conversation'>): boolean {
  if (status === 'disconnected') return false
  return conversation ? conversation.status === 'working' : status === 'running'
}

/** A stop was accepted, and its turn has not ended yet. */
export function isStopping({
  conversation,
}: Pick<ThreadShell, 'conversation'>): boolean {
  return (
    conversation?.status === 'working' &&
    /\bstopping\b/i.test(conversation.statusReason ?? '')
  )
}

const without = (ids: ReadonlySet<string>, id: string) =>
  new Set([...ids].filter((other) => other !== id))

/**
 * Stop a sub-agent and those under it (`harness::stop`). One that finished in
 * the meantime answers `stopping: false`, which is what was asked for. An
 * accepted stop stands until the agent's turn has ended: a loaded chat says so
 * itself (`isStopping`), for one the engine lists it is kept here.
 */
export function useStopSubagent({
  nodes,
}: Pick<ThreadRelationshipGraph, 'nodes'>) {
  const [asked, setAsked] = useState<ReadonlySet<string>>(new Set())
  const [accepted, setAccepted] = useState<ReadonlySet<string>>(new Set())
  const [error, setError] = useState<string | null>(null)
  const stop = useCallback(async (id: string) => {
    setError(null)
    setAsked((ids) => new Set(ids).add(id))
    try {
      if (await stopTurn(await getIiiClient(), id))
        setAccepted((ids) => new Set(ids).add(id))
    } catch (reason) {
      setError(errText(reason))
    } finally {
      setAsked((ids) => without(ids, id))
    }
  }, [])
  useEffect(() => {
    for (const id of accepted) {
      const thread = nodes.get(id)?.thread
      if (!thread || thread.conversation || !canStop(thread))
        setAccepted((ids) => without(ids, id))
    }
  }, [nodes, accepted])
  const stopping = useMemo(
    () => new Set([...asked, ...accepted]),
    [asked, accepted],
  )
  return { stop, stopping, error, dismiss: () => setError(null) }
}
