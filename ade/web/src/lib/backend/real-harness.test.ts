import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import { realBackend } from './real'
import type { ChatStreamOptions, StreamEvent } from './types'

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

  it('names the model’s options once the chat chose one, an empty list too', async () => {
    const options = async (
      modelOptions?: Array<{ id: string; value: string | boolean }>,
    ) => {
      call.mockClear()
      await realBackend.queueMessage?.('hi', 'anthropic::claude-x' as never, {
        sessionId: 's-1',
        messageId: 'm-1',
        modelOptions,
      })
      return sent().options as Record<string, unknown>
    }
    const chosen = [{ id: 'ultracode', value: true }]
    expect((await options(chosen)).model_options).toEqual(chosen)
    expect((await options([])).model_options).toEqual([])
    expect(await options()).not.toHaveProperty('model_options')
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
      reason: 'observing',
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
      reason: 'armed_wake',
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

  it('says when the old agent’s worker is gone, and moves the chat anyway when told to', async () => {
    const refusal = {
      code: 'switch_refused',
      message: 'Codex can’t let go of this chat: its worker is not running.',
      reason: 'release_failed',
      session_id: 's-1',
      from: 'codex',
      to: 'claude-code',
    }
    const reject = (body: Record<string, unknown>) =>
      call.mockRejectedValueOnce({
        code: 'invocation_failed',
        message: `handler error: ${JSON.stringify(body)}`,
      })
    reject({ ...refusal, worker_gone: true })
    expect(await realBackend.switchHarness?.('s-1', 'claude-code')).toEqual({
      status: 'refused',
      code: 'switch_refused',
      message: refusal.message,
      reason: 'release_failed',
      workerGone: true,
    })
    reject(refusal)
    expect(
      await realBackend.switchHarness?.('s-1', 'claude-code'),
    ).not.toHaveProperty('workerGone')
    call.mockResolvedValueOnce({ from: 'codex', to: 'claude-code' })
    await realBackend.switchHarness?.('s-1', 'claude-code', { anyway: true })
    expect(call).toHaveBeenLastCalledWith(
      'harness::switch',
      { session_id: 's-1', harness: 'claude-code', anyway: true },
      { timeoutMs: 60_000 },
    )
  })

  it('returns the question the approval gate needs', async () => {
    const needs_yes = { id: 'yes_1', sentence: 'It may ask less.' }
    call.mockRejectedValueOnce({
      code: 'invocation_failed',
      message: `handler error: ${JSON.stringify({
        code: 'switch_refused',
        message: 'It may ask less.',
        reason: 'needs_yes',
        needs_yes,
      })}`,
    })
    expect(
      await realBackend.switchHarness?.('s-1', 'claude-code'),
    ).toMatchObject({ reason: 'needs_yes', question: needs_yes })
    call.mockResolvedValueOnce({ from: 'codex', to: 'claude-code' })
    await realBackend.switchHarness?.('s-1', 'claude-code')
    expect(call.mock.lastCall?.[1]).toEqual({
      session_id: 's-1',
      harness: 'claude-code',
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

describe('harness::switch that counts with the next message', () => {
  const call = vi.fn()
  beforeEach(() => {
    call.mockReset()
    vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  })
  const pending = { harness: 'claude-code', name: 'Claude Code', picked_at: 1 }

  it('sends all of the pick, and answers what the chat has now', async () => {
    call.mockResolvedValue({
      from: 'codex',
      to: 'claude-code',
      pending,
      earlier: { messages: 42, calls: 7, left_out: 0 },
    })
    expect(
      await realBackend.pickHarness?.('s-1', 'claude-code', {
        model: 'claude-code::opus',
        thinkingLevel: 'high',
        speed: 'fast',
        modelOptions: [{ id: 'thinking', value: true }],
        anyway: true,
      }),
    ).toEqual({
      status: 'picked',
      pending,
      earlier: { messages: 42, calls: 7, leftOut: 0 },
    })
    expect(call).toHaveBeenCalledWith(
      'harness::switch',
      {
        session_id: 's-1',
        harness: 'claude-code',
        when: 'next_message',
        model: 'claude-code::opus',
        thinking_level: 'high',
        speed: 'fast',
        model_options: [{ id: 'thinking', value: true }],
        anyway: true,
      },
      { timeoutMs: 60_000 },
    )
  })

  it('repeats the same pick for the harness to check', async () => {
    const needs_yes = { id: 'yes_1', sentence: 'It may ask less.' }
    const choice = {
      model: 'a::opus',
      thinkingLevel: 'high',
      speed: 'standard',
    }
    call.mockResolvedValueOnce({ pending: { ...pending, needs_yes } })
    const pick = realBackend.pickHarness
    await pick?.('s-1', 'claude-code', choice)
    const first = call.mock.lastCall?.[1]
    await pick?.('s-1', 'claude-code', choice)
    expect(call.mock.lastCall?.[1]).toEqual(first)
    expect(first).toEqual({
      session_id: 's-1',
      harness: 'claude-code',
      when: 'next_message',
      model: 'a::opus',
      thinking_level: 'high',
    })
  })

  it('names no default, and takes a pick back by naming the chat’s own harness', async () => {
    call.mockResolvedValue({ from: 'codex', to: 'claude-code', pending })
    expect(
      await realBackend.pickHarness?.('s-1', 'claude-code', {
        model: null,
        thinkingLevel: 'default',
        speed: 'standard',
      }),
    ).toEqual({ status: 'picked', pending })
    call.mockResolvedValue({ from: 'codex', to: 'codex' })
    expect(await realBackend.pickHarness?.('s-1', 'codex')).toEqual({
      status: 'picked',
      pending: null,
    })
    expect(call.mock.calls.map(([, payload]) => payload)).toEqual([
      { session_id: 's-1', harness: 'claude-code', when: 'next_message' },
      { session_id: 's-1', harness: 'codex', when: 'next_message' },
    ])
  })

  it('hands back a refusal as the plain switch does', async () => {
    call.mockRejectedValueOnce({
      code: 'invocation_failed',
      message: `handler error: ${JSON.stringify({
        code: 'unknown_model',
        message: 'Claude Code has no model "opus" any more.',
        session_id: 's-1',
        to: 'claude-code',
      })}`,
    })
    expect(await realBackend.pickHarness?.('s-1', 'claude-code')).toEqual({
      status: 'refused',
      code: 'unknown_model',
      message: 'Claude Code has no model "opus" any more.',
    })
  })
})

describe('harness::send refusal', () => {
  async function refusedSend(
    body: Record<string, unknown>,
    options: Partial<ChatStreamOptions> = {},
    onSend = () => {},
  ) {
    vi.mocked(getIiiClient).mockResolvedValue({
      call: async (id: string) => {
        if (id !== 'harness::send') return {}
        onSend()
        throw {
          code: 'invocation_failed',
          message: `handler error: ${JSON.stringify(body)}`,
        }
      },
      browserId: 'b',
      on: () => () => {},
      observe: () => () => {},
    } as never)
    for await (const event of realBackend.stream('hi', 'a::b' as never, {
      sessionId: 's-1',
      messageId: 'm-1',
      harness: 'codex',
      approvalGateAvailable: false,
      ...options,
    }))
      return event
  }

  it('says why a chat was not handed over, in the harness’s words', async () => {
    const message = 'Codex is still finishing its last turn.'
    expect(
      await refusedSend({
        code: 'switch_refused',
        message,
        reason: 'agent_busy',
      }),
    ).toMatchObject({
      kind: 'stop-reason',
      handoverRefusal: {
        code: 'switch_refused',
        reason: 'agent_busy',
        message,
      },
    })
    expect(
      await refusedSend({
        code: 'harness_mismatch',
        message: 'x',
        harness: 'codex',
        pending: 'claude-code',
      }),
    ).toMatchObject({ handoverRefusal: { pending: 'claude-code' } })
  })

  it.each(['limits_not_held', 'spoken_command'])(
    'keeps the reason a send was stopped before release (%s)',
    async (code) => {
      const message = 'The agent did not get the message.'
      expect(
        await refusedSend({ code, message, harness: 'codex' }),
      ).toMatchObject({
        handoverRefusal: { code, message },
      })
    },
  )

  it.each(['unknown_effort', 'no_model'])(
    'returns the pick refusal for %s',
    async (code) => {
      const message = 'Pick another one, then try again.'
      expect(await refusedSend({ code, message, to: 'iii' })).toMatchObject({
        handoverRefusal: { code, message },
      })
    },
  )

  it.each([
    'Codex still runs a command in the background: build. Wait for it to finish or stop it, then switch.',
    'Codex waits for your answer. Answer or dismiss it, then switch.',
    'A message for Codex still waits in this chat. Let it through or remove it, then switch.',
  ])('keeps the reason and remedy in %s', async (message) => {
    const body = { code: 'switch_refused', reason: 'agent_busy', message }
    const event = await refusedSend({ ...body, worker_gone: true })
    expect(event).toMatchObject({ handoverRefusal: body })
    expect(event).not.toHaveProperty('handoverRefusal.workerGone')
  })

  it('says it after a Stop too, when nobody reads the stream any more', async () => {
    const stop = new AbortController()
    let failed: unknown[] = []
    await refusedSend(
      { code: 'send_stopped', message: 'Stopped.', harness: 'codex' },
      {
        signal: stop.signal,
        onSendFailed: (...args) => {
          failed = args
        },
      },
      () => stop.abort(),
    )
    await vi.waitFor(() =>
      expect(failed[1]).toMatchObject({
        code: 'send_stopped',
        message: 'Stopped.',
      }),
    )
  })

  it('leaves every other failure of a send as it was', async () => {
    expect(
      await refusedSend({ code: 'harness/state', message: 'x' }),
    ).not.toHaveProperty('handoverRefusal')
  })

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
