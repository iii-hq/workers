import { describe, expect, it } from 'vitest'
import type { FunctionCallMessage, Message } from '@/types/chat'
import {
  assistantHeaderIds,
  formatReplyClock,
  formatTurnDuration,
  harnessTurnOf,
  turnDurationMs,
  turnWorkedMs,
} from './turn-summary'

function call(
  functionId: string,
  input: unknown,
  id = functionId,
): FunctionCallMessage {
  return { id, role: 'function-call', functionId, input, createdAt: 0 }
}

describe('turnDurationMs', () => {
  const messages: Message[] = [
    { id: 'u1', role: 'user', content: 'hi', createdAt: 1000 },
    { id: 'a1', role: 'assistant', content: 'hello', createdAt: 4200 },
    { id: 'u2', role: 'user', content: 'more', createdAt: 9000 },
    { id: 'a2', role: 'assistant', content: 'sure', createdAt: 8000 },
  ]
  it('measures from the user message that started the turn', () => {
    expect(turnDurationMs(messages, 'a1')).toBe(3200)
  })
  it('is null without a preceding user message or with a backwards clock', () => {
    expect(turnDurationMs(messages, 'a2')).toBeNull()
    expect(turnDurationMs(messages.slice(1), 'a1')).toBeNull()
  })
  it('shows no duration for a reply stamped with its message’s own time', () => {
    const copied: Message[] = [
      { id: 'u1', role: 'user', content: 'hi', createdAt: 5000 },
      { id: 'a1', role: 'assistant', content: 'hello', createdAt: 5000 },
    ]
    expect(turnDurationMs(copied, 'a1')).toBeNull()
  })
  it('skips a /compact sent while the turn ran', () => {
    // The harness's command row carries no time of its own: a re-read gives
    // it the time it was read, after the reply.
    const compacted: Message[] = [
      messages[0],
      {
        id: 'e_idem_c1',
        role: 'user',
        content: '/compact',
        createdAt: 99_000,
        command: true,
      },
      messages[1],
    ]
    expect(turnDurationMs(compacted, 'a1')).toBe(3200)
  })

  // The live acceptance: the turn failed on its account's limit, Continue
  // re-ran it 27 s later, and the reply came in under a second.
  const rerun: Message[] = [
    { id: 'e_idem_m1', role: 'user', content: 'Go', createdAt: 1_000 },
    {
      id: 'e_t_1_error',
      role: 'system',
      kind: 'turn-failure',
      content: 'Claude Code usage limit reached.',
      createdAt: 1_500,
    },
    {
      id: 'e_t_2_0_assistant:0',
      role: 'assistant',
      content: 'Done',
      createdAt: 28_400,
    },
  ]

  it('measures a re-run turn from its own start, never the failed turn’s message', () => {
    const starts = new Map([['t_2', 27_700]])
    expect(
      turnDurationMs(rerun, 'e_t_2_0_assistant:0', (t) => starts.get(t)),
    ).toBe(700)
    // A re-run this tab didn't time (another client, a reload): no duration.
    expect(
      turnDurationMs(rerun, 'e_t_2_0_assistant:0', () => undefined),
    ).toBeNull()
    // An earlier turn's reply in between says the same.
    const afterReply: Message[] = [
      rerun[0],
      {
        id: 'e_t_1_0_assistant:0',
        role: 'assistant',
        content: 'Part',
        createdAt: 1_400,
      },
      rerun[2],
    ]
    expect(
      turnDurationMs(afterReply, 'e_t_2_0_assistant:0', () => undefined),
    ).toBeNull()
  })

  it("keeps measuring a turn's later steps from its message", () => {
    const steps: Message[] = [
      { id: 'e_idem_m1', role: 'user', content: 'Go', createdAt: 1_000 },
      {
        id: 'e_t_1_0_assistant:0',
        role: 'assistant',
        content: 'Looking',
        createdAt: 2_000,
      },
      {
        id: 'e_t_1_fc_1',
        role: 'function-call',
        functionId: 'shell::exec',
        input: {},
        createdAt: 2_100,
      },
      {
        id: 'e_t_1_1_assistant:0',
        role: 'assistant',
        content: 'Done',
        createdAt: 9_000,
      },
    ]
    expect(turnDurationMs(steps, 'e_t_1_1_assistant:0', () => undefined)).toBe(
      8_000,
    )
    expect(harnessTurnOf('e_t_1_1_assistant:0')).toBe('t_1')
    expect(harnessTurnOf('e_t_1_1_assistant')).toBe('t_1')
    expect(harnessTurnOf('local-uid')).toBeNull()
  })
})

describe('formatting', () => {
  it('formats durations on a human scale', () => {
    expect(formatTurnDuration(850)).toBe('0.9s')
    expect(formatTurnDuration(48_000)).toBe('48s')
    expect(formatTurnDuration(23 * 60_000 + 37_000)).toBe('23m 37s')
    expect(formatTurnDuration(65 * 60_000)).toBe('1h 05m')
  })
  it('shows only the time for today and adds the day otherwise', () => {
    const now = new Date(2026, 9, 28, 18, 45).getTime()
    expect(formatReplyClock(now, now)).toBe('6:45 PM')
    expect(formatReplyClock(now - 2 * 86_400_000, now)).toBe('Oct 26, 6:45 PM')
  })
  it('always says AM or PM, whatever language the browser writes times in', () => {
    const fiveAm = new Date(2026, 11, 4, 5, 0).getTime()
    expect(formatReplyClock(fiveAm, fiveAm)).toBe('5:00 AM')
    expect(formatReplyClock(fiveAm + 12 * 3_600_000, fiveAm)).toBe('5:00 PM')
  })
})

describe('assistantHeaderIds', () => {
  const reply = (
    id: string,
    model = 'claude-sonnet-5-5',
    agent?: string,
  ): Message => ({
    id,
    role: 'assistant',
    content: id,
    model,
    agent,
    createdAt: 0,
  })

  it('names the author only where it changes, never on the first reply', () => {
    const ids = assistantHeaderIds([
      { id: 'u1', role: 'user', content: 'go', createdAt: 0 },
      reply('a1'),
      call('browser::click', {}),
      reply('a2'),
      reply('a3', 'claude-opus-5-5'),
      reply('a4', 'claude-opus-5-5'),
      { id: 'u2', role: 'user', content: 'again', createdAt: 0 },
      reply('a5', 'claude-opus-5-5'),
      reply('a6', 'claude-opus-5-5', 'pi'),
    ])
    expect([...ids]).toEqual(['a3', 'a6'])
  })

  it('takes a reply without a model for no change', () => {
    const ids = assistantHeaderIds([
      reply('a1', ''),
      reply('a2'),
      reply('a3', ''),
      reply('a4'),
      reply('a5', 'claude-opus-5-5'),
    ])
    expect([...ids]).toEqual(['a5'])
  })
})

describe('turnWorkedMs', () => {
  const at = <T extends Message>(message: T, createdAt: number): T => ({
    ...message,
    createdAt,
  })
  const user = (id: string, createdAt: number): Message => ({
    id,
    role: 'user',
    content: id,
    createdAt,
  })
  const reply = (id: string, createdAt: number): Message => ({
    id,
    role: 'assistant',
    content: id,
    createdAt,
  })
  const turn = [
    user('u1', 1_000),
    at(call('shell::exec', {}, 'c1'), 2_000),
    reply('a1', 3_000),
    at(call('shell::exec', {}, 'c2'), 4_000),
    reply('a2', 49_000),
  ]

  it("is the whole turn's time, on its first batch only", () => {
    expect(turnWorkedMs(turn, 'c1', true)).toBe(48_000)
    expect(turnWorkedMs(turn, 'c2', true)).toBeNull()
  })
  it('waits for the turn to be over', () => {
    expect(turnWorkedMs(turn, 'c1', false)).toBeNull()
    expect(turnWorkedMs([...turn, user('u2', 60_000)], 'c1', false)).toBe(
      48_000,
    )
  })
  it('has none for a turn without a reply, or whose start is not loaded', () => {
    expect(turnWorkedMs(turn.slice(0, 2), 'c1', true)).toBeNull()
    expect(turnWorkedMs(turn.slice(1), 'c1', true)).toBeNull()
    expect(turnWorkedMs(turn, undefined, true)).toBeNull()
  })
})
