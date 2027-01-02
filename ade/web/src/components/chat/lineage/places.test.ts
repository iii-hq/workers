import { describe, expect, it } from 'vitest'
import { placeRows, placesOf } from './places'
import type {
  ThreadRelationshipKind,
  ThreadRelationshipTreeRow,
} from './threadRelationships'

function row(
  threadId: string,
  status: string,
  children: ThreadRelationshipTreeRow[] = [],
  kind: ThreadRelationshipKind = 'subagent',
): ThreadRelationshipTreeRow {
  return {
    threadId,
    fromThreadId: 'main',
    depth: 1,
    edge: { sourceThreadId: 'main', targetThreadId: threadId, kind, status },
    children,
  }
}
const drawn = (rows: ThreadRelationshipTreeRow[], places = placesOf(rows)) => {
  const { current, previous } = placeRows(rows, places)
  return [current, previous].map((group) => group.map((r) => r.threadId))
}

describe('the places of related chats', () => {
  it('folds finished agents, never a fork', () => {
    expect(
      drawn([
        row('fork', 'completed', [], 'fork'),
        row('done', 'completed'),
        row('failed', 'failed'),
        row('busy', 'running'),
        row('asks', 'waiting'),
        row('new', 'pending'),
      ]),
    ).toEqual([
      ['fork', 'busy', 'asks', 'new'],
      ['done', 'failed'],
    ])
  })

  it('never folds the parent of a finished agent', () => {
    const { edge, ...rest } = row('boss', 'completed')
    const parent = { ...rest, edge: { ...edge, targetThreadId: 'main' } }
    expect(drawn([parent])).toEqual([['boss'], []])
  })

  it('keeps a finished parent above while a chat under it works', () => {
    const parent = row('parent', 'completed', [
      row('mid', 'completed', [row('deep', 'running')]),
      row('helper', 'completed'),
    ])
    const rows = [row('old', 'completed'), parent]
    expect(drawn(rows)).toEqual([['parent'], ['old']])
    expect(drawn(parent.children, placesOf(rows))).toEqual([
      ['mid'],
      ['helper'],
    ])
  })

  it('moves nothing when a connection drops', () => {
    const at = (status: string) => drawn([row('a', status), row('b', status)])
    expect(at('disconnected')).toEqual(at('running'))
  })

  it('applies places taken before: nothing moves, a new chat has none', () => {
    const before = [row('a', 'running'), row('b', 'completed')]
    const after = [
      row('c', 'running'),
      row('b', 'running'),
      row('a', 'completed'),
    ]
    expect(drawn(after, placesOf(before))).toEqual(drawn(before))
    // One that was deleted leaves at once: its row would open nothing.
    expect(drawn(after.slice(0, 2), placesOf(before))).toEqual([[], ['b']])
  })

  it('keeps them in one list too, where nothing is folded away', () => {
    const before = [row('a', 'completed'), row('b', 'running')]
    const after = [
      row('c', 'completed'),
      row('b', 'completed'),
      row('a', 'completed'),
    ]
    const { current, previous } = placeRows(after, placesOf(before), {
      flat: true,
    })
    expect(current.map((r) => r.threadId)).toEqual(['a', 'b'])
    expect(previous).toEqual([])
  })
})
