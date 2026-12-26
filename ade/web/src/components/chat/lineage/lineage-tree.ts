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
  /** The family without the parent, `unloaded` included: what this chat led to. */
  readonly total: number
  /** The agents under a listed one that this tab has not loaded, by its id. */
  readonly unloaded: ReadonlyMap<string, number>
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
  const unloaded = unloadedAgents(graph, tree.rows, input.engineSubagents)
  const parents = tree.rows.filter(({ edge }) =>
    isParentThreadRelationship(edge, currentThreadId),
  ).length
  return {
    currentThreadId,
    graph,
    ...tree,
    total: [...unloaded.values()].reduce(
      (sum, count) => sum + count,
      tree.total - parents,
    ),
    unloaded,
    running: lineageRows(tree.rows).filter(
      ({ threadId, edge }) =>
        threadId === edge.targetThreadId && edge.status === 'running',
    ).length,
  }
}

/**
 * The engine counts the agents under each one, the list holds the loaded. Both
 * by who started them: a fork is listed under its source but keeps that link.
 */
function unloadedAgents(
  graph: ThreadRelationshipGraph,
  rows: readonly ThreadRelationshipTreeRow[],
  engineSubagents: LineageThreadsInput['engineSubagents'],
): ReadonlyMap<string, number> {
  const unloaded = new Map<string, number>()
  for (const { session_id, descendants = 0 } of engineSubagents ?? []) {
    const row = lineageRows(rows).find(
      ({ threadId }) => threadId === session_id,
    )
    if (!row) continue
    const family = new Set([session_id])
    for (const { threadId } of lineageRows(row.children)) {
      const startedBy =
        graph.nodes.get(threadId)?.thread?.conversation?.parentId
      if (startedBy && family.has(startedBy)) family.add(threadId)
    }
    const missing = descendants - (family.size - 1)
    if (missing > 0) unloaded.set(session_id, missing)
  }
  return unloaded
}

/** The agents in `rows` and those they started, no fork's or side chat's. */
export function agentRows(
  rows: readonly ThreadRelationshipTreeRow[],
): ThreadRelationshipTreeRow[] {
  return rows.flatMap((row) =>
    row.edge.kind === 'subagent' && row.edge.targetThreadId === row.threadId
      ? [row, ...agentRows(row.children)]
      : [],
  )
}

/** Every row, each followed by those under it. */
export function lineageRows(
  rows: readonly ThreadRelationshipTreeRow[],
): ThreadRelationshipTreeRow[] {
  return rows.flatMap((row) => [row, ...lineageRows(row.children)])
}
