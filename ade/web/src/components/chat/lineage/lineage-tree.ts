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
    // Leave room for the paths the harness kept, including old questions.
    maxRows = DEFAULT_MAX_SUBAGENT_DESCENDANTS +
      (input.engineSubagents?.length ?? 0) +
      (input.nestedSubagents?.length ?? 0),
    maxDepth = Math.max(
      DEFAULT_MAX_SUBAGENT_DEPTH,
      1 + (input.nestedSubagents?.length ?? 0),
    ),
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
  const unloaded = unloadedAgents(graph, tree.rows, input)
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
    running: agentRows(tree.rows).filter(
      ({ edge }) => edge.status === 'running',
    ).length,
  }
}

/**
 * Count from the leaves up. A missing helper belongs to the nearest listed
 * ancestor and already contributes to every count above it. A fork is shown
 * under its source but the harness counts it by its inherited spawn link.
 */
function unloadedAgents(
  graph: ThreadRelationshipGraph,
  rows: readonly ThreadRelationshipTreeRow[],
  { engineSubagents = [], nestedSubagents = [] }: LineageThreadsInput,
): ReadonlyMap<string, number> {
  const unloaded = new Map<string, number>()
  if (!engineSubagents.length) return unloaded
  const expected = new Map<string, number>()
  for (const item of [...engineSubagents, ...nestedSubagents]) {
    if (item.descendants) expected.set(item.session_id, item.descendants)
  }
  const counted = new Map<string, number>()
  for (const { threadId } of lineageRows(rows).reverse()) {
    const below = counted.get(threadId) ?? 0
    const missing = Math.max(0, (expected.get(threadId) ?? 0) - below)
    if (missing) unloaded.set(threadId, missing)
    const parent = graph.nodes.get(threadId)?.thread?.spawnedBy
    if (parent)
      counted.set(parent, (counted.get(parent) ?? 0) + 1 + below + missing)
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
