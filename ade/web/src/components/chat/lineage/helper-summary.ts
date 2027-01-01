import { isWaitingOnAnswer } from '@/lib/chat-activity'
import { agentRows, type Lineage } from './lineage-tree'
import {
  type ThreadRelationshipTreeRow,
  threadRelationshipRowStatus,
} from './threadRelationships'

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

function needsPerson(
  lineage: Lineage,
  { threadId }: ThreadRelationshipTreeRow,
): boolean {
  const conversation = lineage.graph.nodes.get(threadId)?.thread?.conversation
  return (
    conversation !== undefined &&
    // A chat nobody has open keeps old messages: only its status counts then.
    isWaitingOnAnswer(
      conversation,
      conversation.status === 'working' && conversation.hydrated === true,
    )
  )
}

/** What the section's header says: how many of this chat's helpers, at any depth,
 * wait for the person, and how many other chats in it run. */
export function headerSummary(lineage: Lineage): {
  needYou: number
  running: number
} {
  const waiting = agentRows(lineage.rows).filter((row) =>
    needsPerson(lineage, row),
  )
  const both = waiting.filter(({ edge }) => edge.status === 'running').length
  return { needYou: waiting.length, running: lineage.running - both }
}

/** All this chat's helpers, including folded rows and deeper descendants.
 * Missing chats contribute only their known count, never an invented state. */
export function helperSummary(lineage: Lineage): string | null {
  const counts = new Map<State, number>()
  const add = (state: State, count = 1) =>
    counts.set(state, (counts.get(state) ?? 0) + count)
  let total = 0
  for (const row of agentRows(lineage.rows)) {
    const status = threadRelationshipRowStatus(lineage.graph, row)
    if (needsPerson(lineage, row)) {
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
