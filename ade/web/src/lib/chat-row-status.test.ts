import { describe, expect, it } from 'vitest'
import type { Conversation } from '@/types/chat'
import { rowActivity, rowActivityLabel } from './chat-row-activity'
import { rowStatus, rowStatusSince, spokenRowStatus } from './chat-row-status'

type Row = Pick<
  Conversation,
  | 'status'
  | 'statusReason'
  | 'statusFailure'
  | 'statusSince'
  | 'waitingOn'
  | 'needsYou'
  | 'parentId'
>

const observer = { observers: 1, labels: [] }
const statusOf = (
  row: Row,
  options?: { depth?: number; finishedUnseen?: boolean },
) => rowStatus(rowActivity(row, options))

describe('rowStatus', () => {
  it('works through every live phase but a parked one', () => {
    for (const statusReason of [
      undefined,
      'waiting for some-model',
      'running tools',
      'preparing context',
      'compacting context',
      'stopping',
    ])
      expect(statusOf({ status: 'working', statusReason })).toBe('working')
    expect(
      statusOf({
        status: 'working',
        statusReason: 'waiting for pending calls',
      }),
    ).toBe('waiting')
  })

  it('tells what the reader is needed for from what merely waits', () => {
    expect(statusOf({ status: 'working', needsYou: 'approval' })).toBe(
      'approval',
    )
    expect(statusOf({ status: 'working', needsYou: 'input' })).toBe('input')
    expect(statusOf({ status: 'done', statusReason: 'awaiting answer' })).toBe(
      'input',
    )
    expect(statusOf({ status: 'done', waitingOn: observer })).toBe('waiting')
    // Also while its turn still runs, and over the observer it waits with.
    for (const status of ['working', 'done'] as const)
      expect(
        statusOf({ status, waitingOn: observer, needsYou: 'action' }),
      ).toBe('action')
    // A question it ended on comes first, and so does a turn that failed.
    const asks = {
      statusReason: 'awaiting answer',
      needsYou: 'action',
    } as const
    expect(statusOf({ status: 'done', ...asks })).toBe('input')
    expect(statusOf({ status: 'error', needsYou: 'action' })).toBe('failed')
  })

  it('says how a turn ended until it is read, then rests', () => {
    expect(statusOf({ status: 'error' })).toBe('failed')
    expect(statusOf({ status: 'done' }, { finishedUnseen: true })).toBe('done')
    expect(statusOf({ status: 'done' })).toBeNull()
    expect(statusOf({ status: 'done' }, { depth: 1 })).toBeNull()
    expect(statusOf({ status: 'done', statusReason: 'stopped' })).toBeNull()
    expect(statusOf({ status: 'idle' })).toBeNull()
  })

  it('says Limited for a used-up usage limit', () => {
    const row: Row = {
      status: 'error',
      statusReason: 'Reached its usage limit.',
      statusFailure: { code: 'llm.usage_limit', resetsAtMs: 7 },
    }
    expect(statusOf(row)).toBe('limited')
    expect(
      spokenRowStatus('limited', rowActivityLabel(rowActivity(row), row)),
    ).toBe('limited: reached its usage limit.')
  })

  it('does not read a usage limit out of the error text', () => {
    expect(
      statusOf({ status: 'error', statusReason: 'Reached its usage limit.' }),
    ).toBe('failed')
  })
})

describe('rowStatusSince', () => {
  const sinceOf = (row: Row) => rowStatusSince(rowActivity(row), row)
  const statusSince = { status: 'working', since: 10, reasonSince: 40 } as const

  it('counts work from the start of the turn, across its phases', () => {
    expect(
      sinceOf({
        status: 'working',
        statusReason: 'running tools',
        statusSince: { ...statusSince, reason: 'running tools' },
      }),
    ).toBe(10)
  })

  it('counts a parked turn from when it parked', () => {
    const reason = 'waiting for pending calls'
    expect(
      sinceOf({
        status: 'working',
        statusReason: reason,
        statusSince: { ...statusSince, reason },
      }),
    ).toBe(40)
  })

  it('counts a wait on an observer from the end of the turn', () => {
    expect(
      sinceOf({
        status: 'done',
        waitingOn: observer,
        statusSince: { status: 'done', since: 70, reasonSince: 70 },
      }),
    ).toBe(70)
  })

  it('counts nothing it did not hear begin', () => {
    expect(sinceOf({ status: 'working' })).toBeUndefined()
    // The send marked the chat working; the event for it is still to come.
    expect(
      sinceOf({
        status: 'working',
        statusSince: { status: 'done', since: 70, reasonSince: 70 },
      }),
    ).toBeUndefined()
  })

  it('counts no minutes for the other statuses', () => {
    expect(
      sinceOf({ status: 'working', needsYou: 'approval', statusSince }),
    ).toBeUndefined()
  })
})

describe('spokenRowStatus', () => {
  it('says the word on the row, once', () => {
    expect(spokenRowStatus('working', rowActivityLabel('functions', {}))).toBe(
      'working: running functions',
    )
    expect(spokenRowStatus('waiting', rowActivityLabel('observer', {}))).toBe(
      'waiting on an observer',
    )
    expect(spokenRowStatus('approval', rowActivityLabel('approval', {}))).toBe(
      'needs your approval',
    )
  })
})
