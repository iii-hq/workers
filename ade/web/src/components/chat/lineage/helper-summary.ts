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
  limited: 'limited',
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
  return lineage.graph.nodes.get(threadId)?.thread?.needsAnswer === true
}

/** Only this chat's helpers, including folded ones at every depth. */
export function headerSummary(lineage: Lineage) {
  let needYou = 0
  let done = 0
  let waiting = 0
  for (const row of agentRows(lineage.rows)) {
    if (needsPerson(lineage, row)) needYou++
    else if (row.edge.status === 'waiting') waiting++
    else if (row.edge.status === 'completed') done++
  }
  return { needYou, running: lineage.running, waiting, done }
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
        case 'limited':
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
