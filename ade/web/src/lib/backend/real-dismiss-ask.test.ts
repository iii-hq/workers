import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import { realBackend } from './real'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

describe('dismissing a question card', () => {
  const call = vi.fn()
  const entries = (...rows: [string, string][]) => ({
    entries: rows.map(([question_id, state]) => ({
      session_id: 's',
      question_id,
      state,
    })),
  })
  const dismiss = (questionId: string) => {
    if (!realBackend.dismissAsk) throw new Error('not registered')
    return realBackend.dismissAsk('s', questionId)
  }
  beforeEach(() => {
    call.mockReset()
    vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  })

  it('an open ask entry is closed silently: harness::ask::dismiss, never ask::answer', async () => {
    call.mockImplementation(async (fn: string) =>
      fn === 'harness::ask::list' ? entries(['q1', 'open']) : {},
    )
    await expect(dismiss('q1')).resolves.toBe('dismissed')
    expect(call).toHaveBeenLastCalledWith('harness::ask::dismiss', {
      session_id: 's',
      question_id: 'q1',
      by: { channel: 'chat' },
    })
    expect(call.mock.calls.map(([fn]) => fn)).not.toContain(
      'harness::ask::answer',
    )
  })

  it('a card for a secret waits until its time is up, a question after it too', async () => {
    const row = (question_id: string, state: string, more = {}) => ({
      session_id: 's',
      question_id,
      state,
      ...more,
    })
    const secret = { secret: { label: 'npm token' } }
    call.mockImplementation(async (fn: string) =>
      fn === 'harness::ask::list'
        ? {
            entries: [
              row('q1', 'expired'),
              row('q2', 'expired', secret),
              row('q3', 'open', secret),
            ],
          }
        : { settlements: [] },
    )
    expect(await realBackend.askStates?.('s')).toEqual(
      new Map([
        ['q1', true],
        ['q2', false],
        ['q3', true],
      ]),
    )
  })

  it('an entry settled meanwhile is left alone', async () => {
    call.mockResolvedValue(entries(['q1', 'answered']))
    await expect(dismiss('q1')).resolves.toBe('dismissed')
    expect(call).toHaveBeenCalledTimes(1)
  })

  it('a card with no entry is the caller’s to send, then settle', async () => {
    call.mockResolvedValue(entries(['other', 'open']))
    await expect(dismiss('q1')).resolves.toBe('no-entry')
    expect(call).toHaveBeenCalledTimes(1)

    call.mockReset().mockResolvedValue({ settlements: [] })
    await realBackend.settleAsk?.('s', 'q1', 'dismissed', 't1')
    expect(call).toHaveBeenCalledExactlyOnceWith('harness::ask::settle', {
      session_id: 's',
      question_id: 'q1',
      outcome: 'dismissed',
      turn_id: 't1',
    })
  })

  it('an older harness without ask::dismiss rejects instead of messaging the agent', async () => {
    call.mockImplementation(async (fn: string) => {
      if (fn === 'harness::ask::list') return entries(['q1', 'open'])
      throw new Error('function_not_found: harness::ask::dismiss')
    })
    await expect(dismiss('q1')).rejects.toThrow('function_not_found')
  })
})
