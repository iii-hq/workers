import { useMemo, useState } from 'react'
import type { SubagentTurn } from '@/lib/backend/context-items'
import type { Conversation } from '@/types/chat'
import { subagentTick } from './use-related-chat-count'

const NONE: ReadonlySet<string> = new Set()
const WORKING = ':working'

/** The agents of a `subagentTick` that work. */
const workingOf = (tick: string) =>
  tick
    .split('|')
    .filter((entry) => entry.endsWith(WORKING))
    .map((entry) => entry.slice(0, -WORKING.length))

/**
 * The turns as they were read, without those that ended since: a turn read
 * while it ran has no end, and would pass for the agent's next one until the
 * turns are read again.
 */
export function useCurrentTurns(
  turns: readonly SubagentTurn[] | undefined,
  conversations: readonly Conversation[],
  sessionId: string,
): readonly SubagentTurn[] | undefined {
  const tick = useMemo(
    () => subagentTick(conversations, sessionId),
    [conversations, sessionId],
  )
  const [seen, setSeen] = useState({ turns, tick, ended: NONE })
  if (seen.turns !== turns || seen.tick !== tick) {
    const working = new Set(workingOf(tick))
    const ended = workingOf(seen.tick).filter((id) => !working.has(id))
    setSeen({
      turns,
      tick,
      ended: new Set(seen.turns === turns ? [...seen.ended, ...ended] : []),
    })
  }
  const { ended } = seen
  return useMemo(
    () =>
      ended.size
        ? turns?.filter(
            (turn) =>
              turn.ended_at_ms !== undefined || !ended.has(turn.session_id),
          )
        : turns,
    [turns, ended],
  )
}
