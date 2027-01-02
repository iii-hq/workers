import { useMemo } from 'react'
import type { HarnessCatalog } from '@/lib/harnesses'
import type { Conversation } from '@/types/chat'

/** The names the chat's own record has for the agents that had it: the list of
 *  earlier ones, and each line of a move. The newest counts. */
export function knownAgents({
  sessionMetadata,
  messages,
}: Pick<Conversation, 'sessionMetadata' | 'messages'>): Record<string, string> {
  const names: Record<string, string> = {}
  const earlier = sessionMetadata?.earlier_harnesses
  for (const past of Array.isArray(earlier) ? earlier : [])
    if (typeof past?.harness === 'string' && typeof past.name === 'string')
      names[past.harness] = past.name
  for (const message of messages) {
    const move = message.role === 'system' ? message.harnessSwitch : undefined
    if (!move?.handover) continue
    const { oldAgent, newAgent } = move.handover
    if (oldAgent.name) names[move.from] = oldAgent.name
    if (newAgent.name) names[move.to] = newAgent.name
  }
  return names
}

/** The catalogue with the names this chat knows, so an agent that was removed
 *  keeps its name here. The same object while they stay the same. */
export function useKnownAgents(
  catalog: HarnessCatalog,
  { sessionMetadata, messages }: Conversation,
): HarnessCatalog {
  const names = useMemo(
    () => JSON.stringify(knownAgents({ sessionMetadata, messages })),
    [sessionMetadata, messages],
  )
  return useMemo(
    () => (names === '{}' ? catalog : { ...catalog, names: JSON.parse(names) }),
    [catalog, names],
  )
}
