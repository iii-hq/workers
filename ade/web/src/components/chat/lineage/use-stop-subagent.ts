import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { stopTurn } from '@/lib/backend/harness-send'
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import type {
  ThreadRelationshipGraph,
  ThreadShell,
} from './threadRelationships'

/**
 * Whether a sub-agent has a turn to stop: also one parked on a call. One that
 * asked has ended its own.
 */
export function canStop({
  status,
  working,
  conversation,
}: Pick<ThreadShell, 'status' | 'working' | 'conversation'>): boolean {
  if (status === 'disconnected') return false
  return conversation
    ? conversation.status === 'working'
    : (working ?? status === 'running')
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

/** When the turn a stop was for began, by the agent; null when not known. */
type Accepted = ReadonlyMap<string, number | null>

/**
 * Stop a sub-agent and those under it (`harness::stop`). One that finished in
 * the meantime answers `stopping: false`, which is what was asked for. An
 * accepted stop stands until the agent's turn has ended: a loaded chat says so
 * itself (`isStopping`), for one the engine lists it is kept here, and only for
 * the turn that ran when it was asked: an answer that comes late says nothing
 * about the next one.
 */
export function useStopSubagent({
  nodes,
}: Pick<ThreadRelationshipGraph, 'nodes'>) {
  const [asked, setAsked] = useState<ReadonlySet<string>>(new Set())
  const [accepted, setAccepted] = useState<Accepted>(new Map())
  const [error, setError] = useState<string | null>(null)
  const nodesNow = useRef(nodes)
  useEffect(() => {
    nodesNow.current = nodes
  }, [nodes])
  const stop = useCallback(async (id: string) => {
    const began = nodesNow.current.get(id)?.thread?.startedAt ?? null
    setError(null)
    setAsked((ids) => new Set(ids).add(id))
    try {
      if (await stopTurn(await getIiiClient(), id))
        setAccepted((turns) => new Map(turns).set(id, began))
    } catch (reason) {
      setError(errText(reason))
    } finally {
      setAsked((ids) => without(ids, id))
    }
  }, [])
  useEffect(() => {
    for (const [id, began] of accepted) {
      const thread = nodes.get(id)?.thread
      const next =
        began !== null &&
        thread?.startedAt != null &&
        thread.startedAt !== began
      if (!thread || thread.conversation || !canStop(thread) || next)
        setAccepted(
          (turns) => new Map([...turns].filter(([other]) => other !== id)),
        )
    }
  }, [nodes, accepted])
  const stopping = useMemo(
    () => new Set([...asked, ...accepted.keys()]),
    [asked, accepted],
  )
  return { stop, stopping, error, dismiss: () => setError(null) }
}
