import { describe, expect, it } from 'vitest'
import { rowActivity, rowActivityLabel } from './chat-row-activity'

describe('rowActivity', () => {
  it('maps every harness working phase', () => {
    const phase = (statusReason?: string) =>
      rowActivity({ status: 'working', statusReason })
    expect(phase()).toBe('thinking')
    expect(phase('waiting for gpt-5')).toBe('thinking')
    expect(phase('running tools')).toBe('functions')
    expect(phase('running functions')).toBe('functions')
    expect(phase('preparing context')).toBe('preparing')
    expect(phase('queueing next step')).toBe('preparing')
    expect(phase('waiting for pending calls')).toBe('pending')
    expect(phase('compacting context')).toBe('compacting')
    expect(phase('stopping')).toBe('stopping')
  })

  it('ranks error, question, observer, stop, unread finish, then rest', () => {
    const waitingOn = { observers: 1, labels: [] }
    expect(rowActivity({ status: 'error', waitingOn })).toBe('error')
    expect(
      rowActivity({
        status: 'done',
        statusReason: 'awaiting answer',
        waitingOn,
      }),
    ).toBe('question')
    expect(rowActivity({ status: 'done', waitingOn })).toBe('observer')
    expect(
      rowActivity(
        { status: 'done', statusReason: 'stopped' },
        { finishedUnseen: true },
      ),
    ).toBe('stopped')
    expect(rowActivity({ status: 'done' }, { finishedUnseen: true })).toBe(
      'finished',
    )
    expect(rowActivity({ status: 'done' }, { depth: 1 })).toBe('inactive')
    expect(rowActivity({ status: 'done' })).toBe('idle')
    expect(rowActivity({ status: 'idle' }, { depth: 1 })).toBe('idle')
  })

  it('puts what the reader is needed for before the turn that holds for it', () => {
    const held = {
      status: 'working',
      statusReason: 'waiting for pending calls',
    } as const
    expect(rowActivity(held)).toBe('pending')
    expect(rowActivity({ ...held, needsYou: 'approval' })).toBe('approval')
    // iii's own agent goes on after it asked; only parked does it hold.
    const asked = { status: 'working', needsYou: 'question' } as const
    expect(rowActivity(asked)).toBe('thinking')
    expect(
      rowActivity({ ...asked, statusReason: 'waiting for pending calls' }),
    ).toBe('question')
    expect(rowActivity({ ...asked, status: 'done' })).toBe('question')
    // A turn that failed says so, whatever is still open.
    expect(rowActivity({ ...asked, status: 'error' })).toBe('error')
    expect(rowActivity({ status: 'error', needsYou: 'input' })).toBe('error')
    expect(rowActivity({ status: 'working', needsYou: 'input' })).toBe(
      'question',
    )
    expect(rowActivity({ status: 'done', needsYou: 'approval' })).toBe(
      'approval',
    )
  })

  it('tells a used-up limit from any other failure by its code', () => {
    const limited = {
      status: 'error',
      statusFailure: { code: 'llm.usage_limit' },
    } as const
    expect(rowActivity(limited)).toBe('limited')
    expect(
      rowActivity({ ...limited, statusFailure: { code: 'llm.transient' } }),
    ).toBe('error')
    expect(rowActivity({ ...limited, status: 'working' })).toBe('thinking')
    expect(rowActivity({ ...limited, needsYou: 'approval' })).toBe('approval')
    expect(rowActivityLabel('limited', { statusReason: 'week used up' })).toBe(
      'Limited: week used up',
    )
    expect(rowActivityLabel('limited', {})).toBe(
      'Limited: the usage limit is reached',
    )
  })

  it('names an error by its reason', () => {
    expect(rowActivityLabel('error', { statusReason: 'rate limited' })).toBe(
      'Failed: rate limited',
    )
  })
})
