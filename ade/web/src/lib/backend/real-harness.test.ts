import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import { realBackend } from './real'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

describe('harness::send names the conversation’s harness (chat harnesses M2)', () => {
  const call = vi.fn()

  beforeEach(() => {
    call.mockReset()
    call.mockImplementation(async (id: string) =>
      id === 'harness::send'
        ? { session_id: 's-1', turn_id: 't-1', accepted: true }
        : {},
    )
    vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  })

  const sent = () =>
    call.mock.calls.find(([id]) => id === 'harness::send')?.[1] as Record<
      string,
      unknown
    >

  it('sends `harness` beside the model and provider', async () => {
    await realBackend.queueMessage?.('hi', 'anthropic::claude-x' as never, {
      sessionId: 's-1',
      messageId: 'm-1',
      harness: 'iii',
    })
    expect(sent()).toMatchObject({
      session_id: 's-1',
      model: 'claude-x',
      provider: 'anthropic',
      harness: 'iii',
    })
  })

  it('sends no `harness` to an engine without the catalogue', async () => {
    await realBackend.queueMessage?.('hi', 'anthropic::claude-x' as never, {
      sessionId: 's-1',
      messageId: 'm-1',
    })
    expect(sent()).not.toHaveProperty('harness')
  })
})
