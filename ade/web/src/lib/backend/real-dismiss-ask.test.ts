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

  it('an open ask entry is dismissed through the harness, which tells the agent', async () => {
    call.mockImplementation(async (fn: string) =>
      fn === 'harness::ask::list' ? entries(['q1', 'open']) : {},
    )
    await expect(dismiss('q1')).resolves.toBe('dismissed')
    expect(call).toHaveBeenLastCalledWith('harness::ask::answer', {
      session_id: 's',
      question_id: 'q1',
      dismissed: true,
      by: { channel: 'chat' },
    })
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
    await realBackend.settleAsk?.('s', 'q1', 'dismissed')
    expect(call).toHaveBeenCalledExactlyOnceWith('harness::ask::settle', {
      session_id: 's',
      question_id: 'q1',
      outcome: 'dismissed',
    })
  })

  it('a failed answer rejects, so the notice can say so', async () => {
    call.mockImplementation(async (fn: string) => {
      if (fn === 'harness::ask::list') return entries(['q1', 'open'])
      throw new Error(
        'dismissed is only allowed for scope, routine or run_health questions',
      )
    })
    await expect(dismiss('q1')).rejects.toThrow('only allowed')
  })
})
