/**
 * The first three tests are from T3 Code
 * (packages/client-runtime/src/state/threadRelationships.test.ts at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 */
import { describe, expect, it } from 'vitest'
import {
  deriveThreadRelationshipGraph,
  immediateThreadRelationships,
  type ThreadRelationshipKind,
  type ThreadShell,
  threadRelationshipRowStatus,
  threadRelationshipTree,
} from './threadRelationships'

function shell(
  id: string,
  parentThreadId: string | null = null,
  extra: Partial<ThreadShell> = {},
  relationshipToParent: ThreadRelationshipKind = 'subagent',
): ThreadShell {
  return {
    id,
    title: id,
    status: 'completed',
    createdAt: 1,
    updatedAt: null,
    startedAt: null,
    completedAt: null,
    lineage: {
      parentThreadId,
      relationshipToParent: parentThreadId ? relationshipToParent : null,
    },
    ...extra,
  }
}
const LIMITS = { maxRows: 512, maxDepth: 16 }
const ids = (threads: ThreadShell[], of: string, limits = LIMITS) => {
  const walk = (
    rows: ReturnType<typeof threadRelationshipTree>['rows'],
  ): unknown[] =>
    rows.map((row) =>
      row.children.length ? [row.threadId, walk(row.children)] : row.threadId,
    )
  return walk(
    threadRelationshipTree(
      deriveThreadRelationshipGraph({ threads }),
      of,
      limits,
    ).rows,
  )
}

describe('thread relationships', () => {
  it('keeps parent running independent of child completed', () => {
    const graph = deriveThreadRelationshipGraph({
      threads: [
        shell('parent', null, { status: 'running' }),
        shell('child', 'parent', {}, 'fork'),
      ],
    })
    const [up] = immediateThreadRelationships(graph, 'child')
    const [down] = immediateThreadRelationships(graph, 'parent')
    expect(up && threadRelationshipRowStatus(graph, up)).toBe('running')
    expect(down && threadRelationshipRowStatus(graph, down)).toBe('completed')
  })

  it.each(['fork', 'subagent'] as const)(
    'keeps the parent edge of an opened %s whose parent is not loaded',
    (kind) => {
      const graph = deriveThreadRelationshipGraph({
        threads: [shell('child', 'parent', {}, kind)],
      })
      expect(immediateThreadRelationships(graph, 'child')).toEqual([
        expect.objectContaining({
          threadId: 'parent',
          edge: expect.objectContaining({
            sourceThreadId: 'parent',
            targetThreadId: 'child',
            kind,
          }),
        }),
      ])
      expect(graph.nodes.get('parent')?.missing).toBe(true)
    },
  )
})

describe('the whole tree', () => {
  it('puts the parent first, then the newest, each over its own', () => {
    expect(
      ids(
        [
          shell('me', 'boss'),
          shell('boss'),
          shell('sibling', 'boss'),
          shell('old', 'me', { createdAt: 1 }),
          shell('new', 'me', { createdAt: 9 }),
          shell('undated', 'me', { createdAt: null }),
          shell('deep', 'old'),
          shell('deeper', 'deep'),
        ],
        'me',
      ),
    ).toEqual(['boss', 'new', ['old', [['deep', ['deeper']]]], 'undated'])
  })

  it('lists a loop once and never the chat itself', () => {
    expect(
      ids([shell('me', 'c'), shell('b', 'me'), shell('c', 'b')], 'me'),
    ).toEqual(['c', 'b'])
  })

  it('cuts a tree that is too deep or too large and says so', () => {
    const tree = (threads: ThreadShell[]) =>
      threadRelationshipTree(
        deriveThreadRelationshipGraph({ threads }),
        'me',
        LIMITS,
      )
    const many = (parent: (i: number) => string) => [
      shell('me'),
      ...Array.from({ length: 5_000 }, (_, i) => shell(`n${i}`, parent(i))),
    ]
    expect(tree(many((i) => (i ? `n${i - 1}` : 'me')))).toMatchObject({
      total: 16,
      truncated: true,
    })
    expect(tree(many(() => 'me'))).toMatchObject({
      total: 512,
      truncated: true,
    })
    expect(tree([shell('me'), shell('a', 'me')]).truncated).toBe(false)
  })
})
