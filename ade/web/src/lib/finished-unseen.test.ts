import { describe, expect, it } from 'vitest'
import type { Conversation } from '@/types/chat'
import { nextFinishedUnseen, type Seen } from './finished-unseen'

type Row = Pick<Conversation, 'id' | 'status' | 'statusReason' | 'parentId'>
const none = new Set<string>()
const was = (entries: [string, Seen][]) => new Map(entries)

describe('nextFinishedUnseen', () => {
  it('marks a root chat whose turn ended cleanly off screen', () => {
    const rows: Row[] = [{ id: 'a', status: 'done' }]
    const next = nextFinishedUnseen(none, was([['a', 'working']]), rows, none)
    expect([...next]).toEqual(['a'])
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
    expect(nextFinishedUnseen(none, previous, rows, new Set(['open']))).toBe(
      none,
    )
  })

  it('leaves the mark as it was for a chat that only compacts', () => {
    const working: Row[] = ['seen', 'unseen'].map((id) => ({
      id,
      status: 'working',
      statusReason: 'compacting context',
    }))
    const done: Row[] = working.map((row) => ({
      ...row,
      status: 'done',
      statusReason: 'compacted',
    }))
    const unseen = new Set(['unseen'])
    const during = nextFinishedUnseen(unseen, was([]), working, none)
    expect([...during]).toEqual(['unseen'])
    const previous = was([
      ['seen', 'compacting'],
      ['unseen', 'compacting'],
    ])
    const after = nextFinishedUnseen(during, previous, done, none)
    expect([...after]).toEqual(['unseen'])
    // The page slept over the end of a real turn and the compaction after it.
    const slept = was([['seen', 'working']])
    expect([...nextFinishedUnseen(none, slept, done, none)]).toEqual(['seen'])
  })

  it('clears a mark when the chat is opened or works again', () => {
    const unseen = new Set(['a', 'b', 'c'])
    const rows: Row[] = [
      { id: 'a', status: 'done' },
      { id: 'b', status: 'working' },
      { id: 'c', status: 'done' },
    ]
    const next = nextFinishedUnseen(unseen, was([]), rows, new Set(['a']))
    expect([...next]).toEqual(['c'])
  })

  it('keeps a mark for a chat not in the list yet', () => {
    const unseen = new Set(['later'])
    expect(nextFinishedUnseen(unseen, was([]), [], none)).toBe(unseen)
  })
})
