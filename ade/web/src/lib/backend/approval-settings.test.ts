import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import { getSession } from '@/lib/sessions/api'
import { approveAlways, confirmMove } from './approval-settings'

vi.mock('@/lib/sessions/api', () => ({ getSession: vi.fn() }))
vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

const call = vi.fn()

beforeEach(() => {
  call.mockReset()
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
})

describe('confirmMove', () => {
  const question = {
    id: 'yes_1',
    sentence: 'It may ask less.',
    mode: 'manual',
    valid_for_ms: 86_400_000,
  }

  beforeEach(() => {
    vi.mocked(getSession)
      .mockReset()
      .mockResolvedValue({
        title: '  Stored chat  ',
        created_at: 777,
        harness: 'iii',
      } as never)
  })

  it('uses the current stored session for each decision', async () => {
    call.mockResolvedValue({ confirmed_at: 1001, until: 86_401_000 })
    await confirmMove('s1', 'claude-code', question)
    vi.mocked(getSession).mockResolvedValueOnce({
      title: '',
      created_at: 789,
      harness: 'codex',
    } as never)
    await confirmMove('s1', 'iii', question)
    expect(getSession).toHaveBeenCalledTimes(2)
    expect(call.mock.lastCall?.[1]).toMatchObject({
      title: '',
      from: 'codex',
      created_at: 789,
      to: 'iii',
    })
  })

  it.each([
    [undefined, 'older-agent', 'older-agent'],
    ['', '', 'iii'],
    ['current', 'older-agent', 'current'],
  ])(
    'uses the gate source for harness %s and agent %s',
    async (harness, agent, from) => {
      vi.mocked(getSession).mockResolvedValueOnce({
        title: 'Chat',
        created_at: 777,
        harness,
        metadata: { agent },
      } as never)
      await confirmMove('s1', 'claude-code', question)
      expect(call.mock.lastCall?.[1]).toMatchObject({ from })
    },
  )

  it('recognizes the gate’s plain handler error', async () => {
    call.mockRejectedValue({
      code: 'invocation_failed',
      message:
        'handler error: approval/move_changed: The chat or its mode changed meanwhile. Read the question again.',
    })
    expect(await confirmMove('s1', 'iii', question)).toBe('changed')
  })

  it('leaves the question open when the session cannot be read', async () => {
    vi.mocked(getSession).mockResolvedValueOnce(null)
    expect(await confirmMove('s1', 'iii', question)).toBe('refused')
    expect(call).not.toHaveBeenCalled()
  })

  it('asks the gate for this chat, destination and exact question', async () => {
    const clock = vi.spyOn(Date, 'now').mockReturnValue(1000)
    call.mockResolvedValue({ confirmed_at: 1001, until: 86_401_000 })
    try {
      expect(await confirmMove('s1', 'claude-code', question)).toBe('accepted')
    } finally {
      clock.mockRestore()
    }
    expect(call).toHaveBeenCalledExactlyOnceWith('approval::confirm-move', {
      session_id: 's1',
      title: '  Stored chat  ',
      created_at: 777,
      from: 'iii',
      to: 'claude-code',
      question_id: 'yes_1',
      sentence: question.sentence,
      mode: 'manual',
      until: 82_801_000,
    })
  })

  it.each([
    [86_400_000, 60_000],
    [86_400_000, 50 * 60_000],
    [600_000, 60_000],
  ])(
    'asks for %i ms in a way the gate takes with a clock %i ms ahead',
    async (valid_for_ms, ahead) => {
      const gateNow = 1_000_000
      const clock = vi.spyOn(Date, 'now').mockReturnValue(gateNow + ahead)
      call.mockImplementation(async (_, { until }) => {
        if (until <= gateNow || until > gateNow + 86_400_000)
          throw { code: 'approval/invalid_payload' }
        return { confirmed_at: gateNow, until }
      })
      try {
        expect(
          await confirmMove('s1', 'iii', { ...question, valid_for_ms }),
        ).toBe('accepted')
      } finally {
        clock.mockRestore()
      }
    },
  )

  it('returns a changed mode so the harness can supply the current question', async () => {
    call.mockRejectedValue({
      code: 'invocation_failed',
      message:
        'handler error: {"code":"approval/move_changed","message":"Mode changed."}',
    })
    expect(await confirmMove('s1', 'iii', question)).toBe('changed')
  })

  it('does not call the gate without the mode and lifetime', async () => {
    expect(
      await confirmMove('s1', 'iii', {
        id: 'yes_1',
        sentence: 'It may ask less.',
      }),
    ).toBe('refused')
    expect(call).not.toHaveBeenCalled()
  })

  it.each([
    'approval/chat_unread',
    'approval/invalid_payload',
    'approval/not_a_decider',
    'signature_required',
    'function_not_found',
  ])('leaves the move pending on %s', async (code) => {
    call.mockRejectedValue({ code })
    expect(await confirmMove('s1', 'iii', question)).toBe('refused')
  })

  it.each([
    null,
    {},
    { confirmed_at: 'no' },
    { confirmed_at: 1000 },
    { confirmed_at: 1000, until: 999 },
  ])('requires a timestamp in %j', async (answer) => {
    call.mockResolvedValue(answer)
    expect(await confirmMove('s1', 'iii', question)).toBe('refused')
  })
})

describe('approveAlways', () => {
  it('sends the namespace and keeps it on returned entries', async () => {
    call.mockResolvedValue({
      settings: {
        approved_always: [
          {
            namespace: 'laptop',
            function_id: 'shell::exec',
            granted_at: 1,
            granted_by: 'user_click',
          },
        ],
      },
    })
    const s = await approveAlways('s1', 'shell::exec', 'laptop')
    expect(call).toHaveBeenCalledWith('approval::approve-always', {
      session_id: 's1',
      function_id: 'shell::exec',
      namespace: 'laptop',
    })
    expect(s.approved_always[0].namespace).toBe('laptop')
  })

  it('omits namespace when the call has none', async () => {
    call.mockResolvedValue({ settings: {} })
    await approveAlways('s1', 'shell::exec')
    expect(call).toHaveBeenCalledWith('approval::approve-always', {
      session_id: 's1',
      function_id: 'shell::exec',
    })
  })
})
