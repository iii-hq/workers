import { useCallback, useState } from 'react'
import { stopTurn } from '@/lib/backend/harness-send'
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import type { ThreadShell } from './threadRelationships'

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

/**
 * Stop a sub-agent and those under it (`harness::stop`). One that finished in
 * the meantime answers `stopping: false`, which is what was asked for.
 */
export function useStopSubagent() {
  const [stopping, setStopping] = useState<ReadonlySet<string>>(new Set())
  const [error, setError] = useState<string | null>(null)
  const stop = useCallback(async (id: string) => {
    setError(null)
    setStopping((ids) => new Set(ids).add(id))
    try {
      await stopTurn(await getIiiClient(), id)
    } catch (reason) {
      setError(errText(reason))
    } finally {
      setStopping((ids) => {
        const rest = new Set(ids)
        rest.delete(id)
        return rest
      })
    }
  }, [])
  return { stop, stopping, error, dismiss: () => setError(null) }
}
