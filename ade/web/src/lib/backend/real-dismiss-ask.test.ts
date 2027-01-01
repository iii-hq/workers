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
    expect(call).toHaveBeenLastCalledWith(
      'harness::ask::dismiss',
      {
        session_id: 's',
        question_id: 'q1',
        by: { channel: 'chat' },
      },
      expect.anything(),
    )
    expect(call.mock.calls.map(([fn]) => fn)).not.toContain(
      'harness::ask::answer',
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

describe('a question a worker’s agent waits for', () => {
  const row = { session_id: 's', question_id: 'q1', turn_id: 't1' }
  const setUp = (over: Record<string, unknown>) => {
    const call = vi.fn(async (fn: string) =>
      fn === 'harness::ask::list'
        ? { entries: [{ ...row, state: 'open', ...over }] }
        : { settlements: [] },
    )
    vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
    return call
  }

  it('is dismissed by telling it, or it would wait for ever', async () => {
    const call = setUp({ deliver_to: 'claude-code' })
    await expect(realBackend.dismissAsk?.('s', 'q1')).resolves.toBe('dismissed')
    expect(call).toHaveBeenLastCalledWith(
      'harness::ask::answer',
      {
        session_id: 's',
        question_id: 'q1',
        turn_id: 't1',
        dismissed: true,
        by: { channel: 'chat' },
      },
      expect.anything(),
    )
  })

  it('is not dismissed where the harness would not tell it', async () => {
    const call = setUp({
      deliver_to: 'claude-code',
      about: { class: 'security' },
      permission: { v: 2 },
    })
    await expect(realBackend.dismissAsk?.('s', 'q1')).rejects.toThrow(
      'It needs an answer',
    )
    expect(call).toHaveBeenCalledTimes(1)
    expect(await realBackend.askStates?.('s')).toEqual(
      new Map([['q1', 'needs-answer']]),
    )
  })
})

describe('a question its parent agent looks at first', () => {
  it('does not wait on the person, who can still close it', async () => {
    const row = { session_id: 's', state: 'open' }
    const call = vi.fn(async (fn: string) =>
      fn === 'harness::ask::list'
        ? {
            entries: [
              { ...row, question_id: 'q1', waits_on: 'agent' },
              { ...row, question_id: 'q2' },
            ],
          }
        : { settlements: [] },
    )
    vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
    expect(await realBackend.askStates?.('s')).toEqual(
      new Map([
        ['q1', 'settled'],
        ['q2', 'waiting'],
      ]),
    )
    await realBackend.dismissAsk?.('s', 'q1')
    expect(call.mock.lastCall?.[0]).toBe('harness::ask::dismiss')
  })
})
