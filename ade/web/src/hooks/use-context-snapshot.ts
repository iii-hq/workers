import { useCallback, useEffect, useMemo, useState } from 'react'
import {
  parseSnapshotAutocompact,
  type SnapshotAutocompact,
} from '@/lib/autocompact'
import { conversationHarnessId, DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import { getIiiClient } from '@/lib/iii-client'
import { subscribeObserved } from '@/lib/observe-events'
import type { Conversation } from '@/types/chat'

const SCOPE = 'harness_context'
/** What the harness calls the count of an agent that isn't its own. */
const AGENT_ESTIMATOR = 'agent'

/** How full a chat's context is, from the row the header's chip reads too. */
export interface ContextSnapshot {
  total: number
  /** What the input may take; 0 when nobody said. */
  usable: number
  free: number
  autocompact: SnapshotAutocompact | null
  timestamp: number
  /** The harness that counted; none for iii's own. */
  agent?: string
}

function parse(raw: unknown, sessionId: string): ContextSnapshot | null {
  if (!raw || typeof raw !== 'object') return null
  const row = raw as Record<string, unknown>
  if (typeof row.total !== 'number' || typeof row.usable !== 'number')
    return null
  if (row.session_id !== undefined && row.session_id !== sessionId) return null
  return {
    total: row.total,
    usable: row.usable,
    free: typeof row.free === 'number' ? row.free : 0,
    autocompact: parseSnapshotAutocompact(row.autocompact),
    timestamp: typeof row.timestamp === 'number' ? row.timestamp : 0,
    agent: row.estimator === AGENT_ESTIMATOR ? String(row.provider) : undefined,
  }
}

/** When the chat last changed its harness, as far as its messages are here. */
function switchedAt(messages: Conversation['messages']): number {
  let at = -1
  for (const message of messages)
    if (message.role === 'system' && message.kind === 'harness-switch')
      at = Math.max(at, message.createdAt)
  return at
}

/**
 * The live row while `enabled`; null before the first, and after a change of
 * harness until the new one has counted.
 */
export function useContextSnapshot(
  conversation: Pick<Conversation, 'id' | 'harness' | 'status' | 'messages'>,
  enabled: boolean,
): ContextSnapshot | null {
  const { id, messages } = conversation
  const working = conversation.status === 'working'
  const [read, setRead] = useState<{
    id: string
    snapshot: ContextSnapshot
  } | null>(null)
  const take = useCallback(
    (raw: unknown) => {
      const snapshot = parse(raw, id)
      if (!snapshot) return
      // A read may be slower than a change.
      setRead((current) =>
        current?.id === id && current.snapshot.timestamp > snapshot.timestamp
          ? current
          : { id, snapshot },
      )
    },
    [id],
  )
  useEffect(() => {
    if (!enabled) return
    let over = false
    let off: (() => void) | undefined
    subscribeObserved<{ event_type?: string; new_value?: unknown }>(
      'state::on-changed',
      {
        filters: {
          'input.scope': { $eq: SCOPE },
          'input.key': { $eq: id },
        },
      },
      (event) => {
        if (!over && event?.event_type !== 'state:deleted')
          take(event?.new_value)
      },
      { handler: 'iii::console::context-row' },
    )
      .then((dispose) => {
        if (over) dispose()
        else off = dispose
      })
      .catch(() => {})
    return () => {
      over = true
      off?.()
    }
  }, [enabled, id, take])
  // Also when a turn begins or ends: a change just as the observer started
  // reaches nobody.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `working` asks again
  useEffect(() => {
    if (!enabled) return
    let over = false
    getIiiClient()
      .then((client) => client.call('state::get', { scope: SCOPE, key: id }))
      .then((raw) => {
        if (!over) take(raw)
      })
      .catch(() => {})
    return () => {
      over = true
    }
  }, [enabled, id, take, working])
  const harness = conversationHarnessId(conversation)
  const agent = harness === DEFAULT_HARNESS_ID ? undefined : harness
  // A harness the chat comes back to begins anew: its count from before says
  // nothing, also when the one in between never counted.
  const [turn, setTurn] = useState({ id, agent, after: -1 })
  if (turn.id !== id) setTurn({ id, agent, after: -1 })
  else if (turn.agent !== agent) {
    const last = read?.id === id ? read.snapshot : null
    // One of the new harness's own may be there before the chat says so.
    const after = last?.agent === turn.agent ? last?.timestamp : undefined
    setTurn({ id, agent, after: Math.max(turn.after, after ?? -1) })
  }
  // The row outlives a switch, so a page that opens later goes by the messages.
  const switched = useMemo(() => switchedAt(messages), [messages])
  const snapshot = read?.id === id ? read.snapshot : null
  if (!snapshot || snapshot.agent !== agent) return null
  return snapshot.timestamp > Math.max(turn.after, switched) ? snapshot : null
}
