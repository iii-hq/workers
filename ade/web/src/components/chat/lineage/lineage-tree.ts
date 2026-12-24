import {
  DEFAULT_MAX_SUBAGENT_DEPTH,
  DEFAULT_MAX_SUBAGENT_DESCENDANTS,
} from '../active-subagents'
import { type LineageThreadsInput, lineageThreads } from './lineage-threads'
import {
  deriveThreadRelationshipGraph,
  isParentThreadRelationship,
  type ThreadRelationshipGraph,
  type ThreadRelationshipTreeRow,
  threadRelationshipTree,
} from './threadRelationships'

export interface Lineage {
  readonly currentThreadId: string
  readonly graph: ThreadRelationshipGraph
  /** The parent, then each chat of this one with its own under it. */
  readonly rows: readonly ThreadRelationshipTreeRow[]
  /** The family without the parent: what this chat led to. */
  readonly total: number
  readonly running: number
  /** The depth or size limit left chats out. */
  readonly truncated: boolean
}

/** What a chat is to the one it is listed under. */
export type LineageRowKind = 'parent' | 'fork' | 'side' | 'subagent'

export function lineageRowKind(
  { graph, currentThreadId }: Pick<Lineage, 'graph' | 'currentThreadId'>,
  { threadId, edge }: Pick<ThreadRelationshipTreeRow, 'threadId' | 'edge'>,
): LineageRowKind {
  if (isParentThreadRelationship(edge, currentThreadId)) return 'parent'
  if (edge.kind === 'subagent') return 'subagent'
  return graph.nodes.get(threadId)?.thread?.lineage.sideChat ? 'side' : 'fork'
}

export function deriveLineage(
  input: LineageThreadsInput,
  {
    maxRows = DEFAULT_MAX_SUBAGENT_DESCENDANTS,
    maxDepth = DEFAULT_MAX_SUBAGENT_DEPTH,
  } = {},
): Lineage {
  const currentThreadId = input.conversation.id
  const graph = deriveThreadRelationshipGraph({
    threads: lineageThreads(input),
  })
  const tree = threadRelationshipTree(graph, currentThreadId, {
    maxRows,
    maxDepth,
  })
  return {
    currentThreadId,
    graph,
    ...tree,
    total: tree.rows.some(({ edge }) =>
      isParentThreadRelationship(edge, currentThreadId),
    )
      ? tree.total - 1
      : tree.total,
    running: lineageRows(tree.rows).filter(
      ({ threadId, edge }) =>
        threadId === edge.targetThreadId && edge.status === 'running',
    ).length,
  }
}

/** Every row, each followed by those under it. */
export function lineageRows(
  rows: readonly ThreadRelationshipTreeRow[],
): ThreadRelationshipTreeRow[] {
  return rows.flatMap((row) => [row, ...lineageRows(row.children)])
}
