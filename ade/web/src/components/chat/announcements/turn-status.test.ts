import { describe, expect, it } from 'vitest'
import {
  nextTurnStatus,
  type TurnSnapshot,
  type TurnStatusMemory,
} from './turn-status'

const at = (
  statusAt: number,
  fields: Partial<TurnSnapshot> = {},
): TurnSnapshot => ({
  working: false,
  status: 'done',
  statusReason: undefined,
  statusAt,
  questions: [],
  ...fields,
})
const busy = (statusAt: number, fields: Partial<TurnSnapshot> = {}) =>
  at(statusAt, { working: true, status: 'working', ...fields })
const tree = { questionId: 'q1', title: 'Which tree?' }

function hear(looks: readonly TurnSnapshot[]): string[] {
  let memory: TurnStatusMemory | null = null
  const heard: string[] = []
  for (const look of looks) {
    const next = nextTurnStatus(memory, look)
    memory = next.memory
    if (next.news.status) heard.push(next.news.status)
    if (next.news.failure) heard.push(`! ${next.news.failure}`)
  }
  return heard
}

describe('nextTurnStatus', () => {
  it('follows a turn from start to finish, once each', () => {
    expect(hear([at(1), busy(1), busy(2), busy(3), at(4), at(4)])).toEqual([
      'Working',
      'Done',
    ])
  })

  it('stays silent about what was there when the chat opened', () => {
    expect(hear([at(1), at(1)])).toEqual([])
    expect(hear([busy(1), busy(2)])).toEqual([])
    expect(hear([at(1, { status: 'error' }), at(1)])).toEqual([])
    expect(hear([at(1, { questions: [tree] }), at(1)])).toEqual([])
  })

  it('says the end of a turn that ran when the chat opened', () => {
    expect(hear([busy(1), at(2)])).toEqual(['Done'])
  })

  it('says Stopped once the harness confirms it', () => {
    const stopping = at(2, { status: 'working', statusReason: 'stopping' })
    expect(
      hear([at(1), busy(2), stopping, at(3, { statusReason: 'stopped' })]),
    ).toEqual(['Working', 'Stopped'])
    // It finished before the stop reached it.
    expect(hear([at(1), busy(2), stopping, at(3)])).toEqual(['Working', 'Done'])
  })

  it('says why a turn failed', () => {
    const failed = at(3, { status: 'error', statusReason: 'no credit left' })
    expect(hear([at(1), busy(2), failed, failed])).toEqual([
      'Working',
      '! response failed: no credit left',
    ])
  })

  it('leaves a send that never arrived to the chat, and hears the retry', () => {
    expect(hear([at(1), busy(1), at(1), busy(1), busy(2), at(3)])).toEqual([
      'Working',
      'Working',
      'Done',
    ])
  })

  it('asks once, whether the card or the status comes first', () => {
    const waits = at(3, { statusReason: 'awaiting answer' })
    const asks = { questions: [tree] }
    const said = ['Working', 'Needs your answer: Which tree?']
    expect(
      hear([at(1), busy(2), busy(2, asks), { ...waits, ...asks }, waits]),
    ).toEqual(said)
    expect(hear([at(1), busy(2), { ...waits, ...asks }])).toEqual(said)
    expect(hear([at(1), busy(2), waits, { ...waits, ...asks }])).toEqual([
      'Working',
      'Needs your answer',
    ])
  })

  it('ignores what a command puts back, even without a completion event', () => {
    const failed = { status: 'error', statusReason: 'no credit' } as const
    for (const before of [{}, failed, { statusReason: 'stopped' }]) {
      const command = busy(2, { compacting: true, statusReason: 'anything' })
      expect(hear([at(1, before), command, at(3, before)])).toEqual([])
      expect(hear([command, at(3, before)])).toEqual([])
    }
  })

  it('hears the next turn even when the idle status never arrived', () => {
    const command = busy(2, { compacting: true })
    expect(hear([at(1), command, busy(3), at(4)])).toEqual(['Done'])
    expect(hear([at(1), command, busy(2, { newTurn: true }), at(4)])).toEqual([
      'Done',
    ])
  })

  it('keeps following the turn a command runs beside', () => {
    const turn = busy(2, { newTurn: true })
    expect(hear([at(1), turn, busy(2, { compacting: true }), at(4)])).toEqual([
      'Working',
      'Done',
    ])
  })
})
