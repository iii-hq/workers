/**
 * From T3 Code (packages/client-runtime/src/state/threadRelationships.ts at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: plain ids and milliseconds for T3's contract types; no
 * context transfers, which iii has none of; and `threadRelationshipTree`,
 * which walks past the first level.
 */
import type { Conversation } from '@/types/chat'

export type ThreadRelationshipKind = 'fork' | 'subagent'

/** A chat as the lineage draws it; `lineage-threads.ts` makes them. */
export interface ThreadShell {
  readonly id: string
  readonly title: string
  /** T3's words: `running`, `pending`, `waiting`, `completed`, `failed`, … */
  readonly status: string
  readonly createdAt: number | null
  /** When it last changed, where that is known. */
  readonly updatedAt: number | null
  /** Its last turn's start and end; null where the engine names none. */
  readonly startedAt: number | null
  readonly completedAt: number | null
  readonly lineage: {
    readonly parentThreadId: string | null
    readonly relationshipToParent: ThreadRelationshipKind | null
    readonly sideChat?: boolean
  }
  /** The name a sub-agent was spawned with, where its title says another. */
  readonly name?: string
  /** A side chat's own messages. */
  readonly messageCount?: number | null
  /** A question, distinct from a pending call. */
  readonly needsAnswer?: boolean
  /** The spawn link a fork may have inherited. */
  readonly spawnedBy?: string
  /** The engine says its turn runs, a parked one included. */
  readonly working?: boolean
  /** What this tab holds of it; absent for a chat only the engine lists. */
  readonly conversation?: Conversation
}

export interface ThreadRelationshipNode {
  readonly threadId: string
  readonly thread: ThreadShell | null
  readonly missing: boolean
}

export interface ThreadRelationshipEdge {
  readonly sourceThreadId: string
  readonly targetThreadId: string
  readonly kind: ThreadRelationshipKind
  readonly status: string | null
}

export interface ThreadRelationshipGraph {
  readonly nodes: ReadonlyMap<string, ThreadRelationshipNode>
  readonly edges: ReadonlyArray<ThreadRelationshipEdge>
}

export interface ThreadRelationshipWalkRow {
  readonly threadId: string
  readonly fromThreadId: string
  readonly depth: number
  readonly edge: ThreadRelationshipEdge
}

export function deriveThreadRelationshipGraph(input: {
  readonly threads: ReadonlyArray<ThreadShell>
}): ThreadRelationshipGraph {
  const nodes = new Map<string, ThreadRelationshipNode>()
  for (const thread of input.threads) {
    if (!nodes.has(thread.id))
      nodes.set(thread.id, { threadId: thread.id, thread, missing: false })
  }
  const edges: ThreadRelationshipEdge[] = []
  for (const { thread } of [...nodes.values()]) {
    const parentThreadId = thread?.lineage.parentThreadId
    if (!thread || !parentThreadId) continue
    if (!nodes.has(parentThreadId)) {
      nodes.set(parentThreadId, {
        threadId: parentThreadId,
        thread: null,
        missing: true,
      })
    }
    edges.push({
      sourceThreadId: parentThreadId,
      targetThreadId: thread.id,
      kind:
        thread.lineage.relationshipToParent === 'subagent'
          ? 'subagent'
          : 'fork',
      status: thread.status,
    })
  }
  return { nodes, edges }
}

export function immediateThreadRelationships(
  graph: ThreadRelationshipGraph,
  threadId: string,
): ReadonlyArray<ThreadRelationshipWalkRow> {
  const visited = new Set<string>()
  const rows: ThreadRelationshipWalkRow[] = []

  for (const edge of graph.edges) {
    const relatedId =
      edge.sourceThreadId === threadId
        ? edge.targetThreadId
        : edge.targetThreadId === threadId
          ? edge.sourceThreadId
          : null
    if (relatedId === null || visited.has(relatedId)) continue
    visited.add(relatedId)
    rows.push({ threadId: relatedId, fromThreadId: threadId, depth: 1, edge })
  }

  return rows
}

export function isParentThreadRelationship(
  edge: ThreadRelationshipEdge,
  currentThreadId: string,
): boolean {
  return edge.targetThreadId === currentThreadId
}

export function threadRelationshipRowStatus(
  graph: ThreadRelationshipGraph,
  row: Pick<ThreadRelationshipWalkRow, 'threadId' | 'edge'>,
): string | null {
  if (row.threadId === row.edge.targetThreadId) return row.edge.status
  return graph.nodes.get(row.threadId)?.thread?.status ?? null
}

/** The parent first, then newest-created first. */
export function orderThreadLineageRows<
  Row extends ThreadRelationshipWalkRow,
>(input: {
  readonly graph: ThreadRelationshipGraph
  readonly rows: ReadonlyArray<Row>
  readonly currentThreadId: string
}): Row[] {
  const pinRank = (row: Row): number =>
    isParentThreadRelationship(row.edge, input.currentThreadId) ? 0 : 1
  const createdAt = (row: Row): number | null =>
    input.graph.nodes.get(row.threadId)?.thread?.createdAt ?? null

  return [...input.rows].sort((left, right) => {
    const rankDelta = pinRank(left) - pinRank(right)
    if (rankDelta !== 0) return rankDelta
    const leftCreatedAt = createdAt(left)
    const rightCreatedAt = createdAt(right)
    if (leftCreatedAt !== rightCreatedAt) {
      if (leftCreatedAt === null) return 1
      if (rightCreatedAt === null) return -1
      return rightCreatedAt - leftCreatedAt
    }
    return left.threadId < right.threadId
      ? -1
      : left.threadId > right.threadId
        ? 1
        : 0
  })
}

export interface ThreadRelationshipTreeRow extends ThreadRelationshipWalkRow {
  readonly children: ThreadRelationshipTreeRow[]
}

/**
 * iii's addition: every chat below this one, under the one it belongs to.
 * Breadth first with a limit on depth and size, so a tree too large to draw
 * loses its deepest chats; `visited` makes a loop in the links harmless.
 */
export function threadRelationshipTree(
  graph: ThreadRelationshipGraph,
  threadId: string,
  { maxRows, maxDepth }: { maxRows: number; maxDepth: number },
): {
  readonly rows: ThreadRelationshipTreeRow[]
  readonly total: number
  readonly truncated: boolean
} {
  const below = new Map<string, ThreadRelationshipEdge[]>()
  for (const edge of graph.edges) {
    const siblings = below.get(edge.sourceThreadId)
    if (siblings) siblings.push(edge)
    else below.set(edge.sourceThreadId, [edge])
  }
  const root: ThreadRelationshipTreeRow[] = []
  const queue: {
    row: ThreadRelationshipWalkRow
    into: ThreadRelationshipTreeRow[]
  }[] = immediateThreadRelationships(graph, threadId).map((row) => ({
    row,
    into: root,
  }))
  const levels = [root]
  const visited = new Set([threadId, ...queue.map(({ row }) => row.threadId)])
  let total = 0
  let truncated = false
  for (let next = queue.shift(); next; next = queue.shift()) {
    const { row, into } = next
    if (total >= maxRows || row.depth > maxDepth) {
      truncated = true
      continue
    }
    total += 1
    const placed: ThreadRelationshipTreeRow = { ...row, children: [] }
    into.push(placed)
    levels.push(placed.children)
    if (isParentThreadRelationship(row.edge, threadId)) continue
    for (const edge of below.get(row.threadId) ?? []) {
      if (visited.has(edge.targetThreadId)) continue
      visited.add(edge.targetThreadId)
      queue.push({
        row: {
          threadId: edge.targetThreadId,
          fromThreadId: row.threadId,
          depth: row.depth + 1,
          edge,
        },
        into: placed.children,
      })
    }
  }
  for (const level of levels) {
    const ordered = orderThreadLineageRows({
      graph,
      rows: level,
      currentThreadId: threadId,
    })
    level.splice(0, level.length, ...ordered)
  }
  return { rows: root, total, truncated }
}
