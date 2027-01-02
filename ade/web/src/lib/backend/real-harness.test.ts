import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import { realBackend } from './real'
import type { StreamEvent } from './types'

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

describe('harness::send asks for a hold after a restart', () => {
  const call = vi.fn()
  const sent = () => call.mock.calls.find(([id]) => id === 'harness::send')?.[1]
  const ids = { sessionId: 's-1', messageId: 'm-1' }
  const model = 'anthropic::claude-x' as never

  beforeEach(() => {
    call.mockReset().mockResolvedValue({})
    vi.mocked(getIiiClient).mockResolvedValue({
      call,
      browserId: 'b',
      on: () => () => {},
      observe: () => () => {},
    } as never)
  })

  it.each([
    ['a chat', {}],
    ['a side chat', { sideChatLocked: true }],
  ])('for a message of %s that is queued', async (_where, more) => {
    await realBackend.queueMessage?.('hi', model, { ...ids, ...more })
    expect(sent().options.hold_on_restart).toBe(true)
  })

  it.each([
    ['a chat', {}],
    ['a side chat', { sideChatLocked: true }],
  ])(
    'a message of %s waits for the end only when asked to',
    async (_where, more) => {
      await realBackend.queueMessage?.('hi', model, { ...ids, ...more })
      expect(sent().options.after_turn).toBeUndefined()
      call.mockClear()
      await realBackend.queueMessage?.('hi', model, {
        ...ids,
        ...more,
        afterTurn: true,
      })
      expect(sent().options.after_turn).toBe(true)
    },
  )

  it('its model is the conversation’s, unless a lock holds it', async () => {
    await realBackend.queueMessage?.('hi', model, ids)
    expect(sent().options.model_follows).toBe(true)
    call.mockClear()
    await realBackend.queueMessage?.('hi', model, {
      ...ids,
      sideChatLocked: true,
    })
    expect(sent().options.model_follows).toBeUndefined()
    call.mockClear()
    await realBackend.sendCompactCommand?.('s-1', model, '/compact', 'm-1')
    expect(sent().options.model_follows).toBe(true)
  })

  it('for a message that opens a stream', async () => {
    call.mockRejectedValue(new Error('refused'))
    for await (const _ of realBackend.stream('hi', model, {
      ...ids,
      approvalGateAvailable: false,
    }));
    expect(sent().options.hold_on_restart).toBe(true)
  })

  it('for a /compact, which can wait for the agent', async () => {
    await realBackend.sendCompactCommand?.('s-1', model, '/compact', 'm-1')
    expect(sent().options.hold_on_restart).toBe(true)
  })
})

describe('harness::switch', () => {
  const call = vi.fn()
  beforeEach(() => {
    call.mockReset()
    vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  })

  it('moves the chat, with room for the release under the lock', async () => {
    call.mockResolvedValue({
      session_id: 's-1',
      from: 'codex',
      to: 'claude-code',
    })
    expect(await realBackend.switchHarness?.('s-1', 'claude-code')).toEqual({
      status: 'switched',
      from: 'codex',
      to: 'claude-code',
    })
    expect(call).toHaveBeenCalledWith(
      'harness::switch',
      { session_id: 's-1', harness: 'claude-code' },
      { timeoutMs: 60_000 },
    )
    call.mockResolvedValue(null)
    expect(await realBackend.switchHarness?.('s-1', 'claude-code')).toEqual({
      status: 'switched',
      from: '',
      to: 'claude-code',
    })
  })

  it('hands back a refusal’s code and its sentence as written', async () => {
    const refusal = (body: Record<string, unknown>) => ({
      code: 'invocation_failed',
      message: `handler error: ${JSON.stringify(body)}`,
    })
    const sentence =
      'This chat has observers that would notify it: deploy finished. Remove them, then switch.'
    call.mockRejectedValueOnce(
      refusal({
        code: 'switch_refused',
        message: sentence,
        reason: 'observing',
        session_id: 's-1',
        from: 'codex',
        to: 'claude-code',
      }),
    )
    expect(await realBackend.switchHarness?.('s-1', 'claude-code')).toEqual({
      status: 'refused',
      code: 'switch_refused',
      message: sentence,
    })
    // A harness built before the observer rename sends the legacy reason
    // `armed_wake`; the refusal reads the same.
    call.mockRejectedValueOnce(
      refusal({
        code: 'switch_refused',
        message: sentence,
        reason: 'armed_wake',
        session_id: 's-1',
        from: 'codex',
        to: 'claude-code',
      }),
    )
    expect(await realBackend.switchHarness?.('s-1', 'claude-code')).toEqual({
      status: 'refused',
      code: 'switch_refused',
      message: sentence,
    })
    call.mockRejectedValueOnce(
      refusal({
        code: 'target_unavailable',
        message: 'Claude Code is not ready.',
        session_id: 's-1',
        to: 'claude-code',
      }),
    )
    expect(await realBackend.switchHarness?.('s-1', 'claude-code')).toEqual({
      status: 'refused',
      code: 'target_unavailable',
      message: 'Claude Code is not ready.',
    })
  })

  it('reports a transport failure as a refusal with no code', async () => {
    call.mockRejectedValue(new Error('TIMEOUT: invocation timed out'))
    expect(await realBackend.switchHarness?.('s-1', 'claude-code')).toEqual({
      status: 'refused',
      code: null,
      message: expect.stringContaining('TIMEOUT'),
    })
  })
})

describe('harness::send refusal', () => {
  it('keeps a refused send’s code on the stop reason', async () => {
    const call = vi.fn(async (id: string) => {
      if (id === 'harness::send')
        throw {
          code: 'invocation_failed',
          message: `handler error: ${JSON.stringify({
            code: 'harness_mismatch',
            message:
              'Session s-1 runs in "claude-code", not "codex". Its harness can be switched from the harness selector.',
            session_id: 's-1',
            harness: 'claude-code',
            requested: 'codex',
          })}`,
        }
      return {}
    })
    vi.mocked(getIiiClient).mockResolvedValue({
      call,
      browserId: 'b',
      on: () => () => {},
      observe: () => () => {},
    } as never)
    const events: StreamEvent[] = []
    for await (const event of realBackend.stream(
      'hi',
      'anthropic::claude-x' as never,
      {
        sessionId: 's-1',
        messageId: 'm-1',
        harness: 'codex',
        approvalGateAvailable: false,
      },
    ))
      events.push(event)
    expect(events[0]).toMatchObject({
      kind: 'stop-reason',
      reason: 'error',
      code: 'harness_mismatch',
    })
  })
})
