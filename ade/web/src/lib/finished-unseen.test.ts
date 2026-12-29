import { describe, expect, it } from 'vitest'
import type { Conversation } from '@/types/chat'
import { nextFinishedUnseen } from './finished-unseen'

type Row = Pick<Conversation, 'id' | 'status' | 'statusReason' | 'parentId'>
const none = new Set<string>()
const was = (entries: [string, Conversation['status']][]) => new Map(entries)
const marks = (...ids: string[]) =>
  new Map(ids.map((id) => [id, null] as const))
const at = (row: Row) => ({ ...row, updatedAt: 1 })

describe('nextFinishedUnseen', () => {
  it('marks a root chat whose turn ended cleanly off screen', () => {
    const rows: Row[] = [{ id: 'a', status: 'done' }]
    const next = nextFinishedUnseen(
      marks(),
      was([['a', 'working']]),
      rows.map(at),
      none,
    )
    expect([...next.keys()]).toEqual(['a'])
  })

  it('never marks on a first snapshot, a stop, a sub-agent, or the open chat', () => {
    const rows: Row[] = [
      { id: 'first', status: 'done' },
      { id: 'stop', status: 'done', statusReason: 'stopped' },
      { id: 'child', status: 'done', parentId: 'root' },
      { id: 'open', status: 'done' },
    ]
    const previous = was([
      ['stop', 'working'],
      ['child', 'working'],
      ['open', 'working'],
    ])
    const unseen = marks()
    expect(
      nextFinishedUnseen(unseen, previous, rows.map(at), new Set(['open'])),
    ).toBe(unseen)
  })

  it('clears a mark when the chat is opened or works again', () => {
    const unseen = marks('a', 'b', 'c')
    const rows: Row[] = [
      { id: 'a', status: 'done' },
      { id: 'b', status: 'working' },
      { id: 'c', status: 'done' },
    ]
    const next = nextFinishedUnseen(
      unseen,
      was([]),
      rows.map(at),
      new Set(['a']),
    )
    expect([...next.keys()]).toEqual(['c'])
  })

  it('keeps a mark for a chat not in the list yet', () => {
    const unseen = marks('later')
    expect(nextFinishedUnseen(unseen, was([]), [], none)).toBe(unseen)
  })
})
