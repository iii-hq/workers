import { isWaitingOnAnswer } from '@/lib/chat-activity'
import { agentRows, type Lineage } from './lineage-tree'
import { threadRelationshipRowStatus } from './threadRelationships'

const WORDS = {
  needsYou: 'needs you',
  running: 'at work',
  pending: 'queued',
  waiting: 'waiting',
  completed: 'done',
  failed: 'failed',
  interrupted: 'stopped',
  idle: 'idle',
  disconnected: 'disconnected',
  unknown: 'unknown',
  unloaded: 'not loaded',
} as const
type State = keyof typeof WORDS

/** All this chat's helpers, including folded rows and deeper descendants.
 * Missing chats contribute only their known count, never an invented state. */
export function helperSummary(lineage: Lineage): string | null {
  const counts = new Map<State, number>()
  const add = (state: State, count = 1) =>
    counts.set(state, (counts.get(state) ?? 0) + count)
  let total = 0
  for (const row of agentRows(lineage.rows)) {
    const conversation = lineage.graph.nodes.get(row.threadId)?.thread
      ?.conversation
    const status = threadRelationshipRowStatus(lineage.graph, row)
    if (
      conversation &&
      isWaitingOnAnswer(conversation, conversation.status === 'working')
    ) {
      add('needsYou')
    } else {
      switch (status) {
        case 'running':
        case 'pending':
        case 'waiting':
        case 'completed':
        case 'failed':
        case 'interrupted':
        case 'idle':
        case 'disconnected':
          add(status)
          break
        default:
          add('unknown')
      }
    }
    const unloaded = lineage.unloaded.get(row.threadId) ?? 0
    if (unloaded > 0) add('unloaded', unloaded)
    total += 1 + unloaded
  }
  if (total < 2) return null
  const parts = (Object.entries(WORDS) as [State, string][]).flatMap(
    ([state, words]) => {
      const count = counts.get(state) ?? 0
      if (!count) return []
      return [
        `${count} ${state === 'needsYou' && count > 1 ? 'need you' : words}`,
      ]
    },
  )
  return `${lineage.truncated ? 'At least ' : ''}${total} helpers: ${parts.join(', ')}`
}
