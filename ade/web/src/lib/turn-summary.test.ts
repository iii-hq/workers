import { describe, expect, it } from 'vitest'
import type { FunctionCallMessage, Message } from '@/types/chat'
import {
  assistantHeaderIds,
  changedFilesFromCalls,
  formatReplyClock,
  formatTurnDuration,
  harnessTurnOf,
  lastReplies,
  turnDurationMs,
} from './turn-summary'

function call(
  functionId: string,
  input: unknown,
  id = functionId,
): FunctionCallMessage {
  return { id, role: 'function-call', functionId, input, createdAt: 0 }
}

describe('changedFilesFromCalls', () => {
  it('counts lines written by the coder and merges by path', () => {
    const files = changedFilesFromCalls([
      call('coder::create-file', {
        files: [{ path: '/repo/src/App.tsx', content: 'a\nb\nc' }],
      }),
      call(
        'coder::update-file',
        {
          files: [
            {
              path: '/repo/src/App.tsx',
              ops: [
                { op: 'insert', at_line: 1, content: 'x\ny' },
                { op: 'remove', from_line: 2, to_line: 4 },
                { op: 'replace', pattern: 'a', replacement: 'b' },
              ],
            },
          ],
        },
        'u1',
      ),
      call('coder::delete-file', { paths: ['/repo/old.txt'] }),
    ])
    expect(files).toEqual([
      {
        path: '/repo/src/App.tsx',
        name: 'App.tsx',
        additions: 6,
        deletions: 4,
        kind: 'write',
      },
      {
        path: '/repo/old.txt',
        name: 'old.txt',
        additions: 0,
        deletions: 0,
        kind: 'delete',
      },
    ])
  })

  it('reads shell writes and peels the iii envelope', () => {
    const files = changedFilesFromCalls([
      call('shell::fs::write', {
        content: [{ type: 'text', text: '' }],
        details: { path: '/w/notes.md', content: 'one\ntwo' },
      }),
      call('shell::fs::sed', { path: '/w/notes.md' }, 's1'),
      call('shell::exec', { command: 'ls' }),
    ])
    expect(files).toEqual([
      {
        path: '/w/notes.md',
        name: 'notes.md',
        additions: 3,
        deletions: 1,
        kind: 'write',
      },
    ])
  })

  it('ignores calls still waiting for approval', () => {
    expect(
      changedFilesFromCalls([
        {
          ...call('coder::create-file', {
            files: [{ path: '/a', content: 'x' }],
          }),
          pendingApproval: true,
        },
      ]),
    ).toEqual([])
  })
})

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

  it('names the author once in the chat, again only when it changes', () => {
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
    // a5 is a new turn on the same model: no header repeated.
    expect([...ids]).toEqual(['a1', 'a3', 'a6'])
  })
})

describe('lastReplies', () => {
  const says = (id: string, content = 'words') =>
    ({ id, role: 'assistant', content, createdAt: 1 }) as Message
  const asks = (id: string, more = {}) =>
    ({ id, role: 'user', content: 'ask', createdAt: 1, ...more }) as Message
  const does = (id: string) =>
    ({ id, role: 'function-call', functionId: 'f', createdAt: 1 }) as Message
  const lines = (messages: Message[], working = false) =>
    [...lastReplies(messages, working)].map(
      ([id, calls]) => `${id}: ${calls.map((c) => c.id).join(' ')}`,
    )

  it('is the last one of each turn, with every call of it', () => {
    expect(
      lines([
        asks('a'),
        does('c1'),
        says('note'),
        does('c2'),
        says('answer'),
        asks('b'),
        says('second'),
        does('c3'),
      ]),
    ).toEqual(['answer: c1 c2', 'second: c3'])
  })

  it('has none for the turn the agent is at', () => {
    const chat = [asks('a'), says('answer'), asks('b'), says('note'), does('c')]
    expect(lines(chat, true)).toEqual(['answer: '])
    expect(lines(chat.slice(0, 3), true)).toEqual(['answer: '])
  })

  it('goes on under a message sent into the turn', () => {
    const chat = [
      asks('a'),
      says('e_t1_1_assistant:0'),
      asks('b'),
      does('c1'),
      says('e_t1_2_assistant:0'),
      asks('c'),
      says('e_t2_1_assistant:0'),
      asks('d'),
      does('e_t2_2_assistant:0'),
    ]
    expect(lines(chat)).toEqual([
      'e_t1_2_assistant:0: c1',
      'e_t2_1_assistant:0: e_t2_2_assistant:0',
    ])
  })

  it('takes a notice that sets off the agent for a new turn', () => {
    const notice = {
      id: 'e_idem_cc_wake_1',
      role: 'system',
      kind: 'notice',
      content: 'The build is done.',
      createdAt: 1,
    } as Message
    const chat = [asks('a'), does('c1'), says('cc_msg_1'), notice, does('c2')]
    expect(lines([...chat, says('cc_msg_2')])).toEqual([
      'cc_msg_1: c1',
      'cc_msg_2: c2',
    ])
  })

  it('gives no turn the files of another one', () => {
    const over = (id: string) =>
      ({ id, role: 'system', content: '', createdAt: 1 }) as Message
    // Stopped without a word.
    expect(
      lines([asks('a'), does('c1'), over('x_stopped'), asks('b'), says('two')]),
    ).toEqual(['two: '])
    // Tried again, without a message.
    expect(
      lines([
        asks('a'),
        does('e_t1_1_assistant:1'),
        says('e_t1_2_assistant:0'),
        does('e_t2_1_assistant:1'),
        says('e_t2_2_assistant:0'),
      ]),
    ).toEqual([
      'e_t1_2_assistant:0: e_t1_1_assistant:1',
      'e_t2_2_assistant:0: e_t2_1_assistant:1',
    ])
  })

  it('has none under a note while the agent goes on after a message', () => {
    const note = { ...says('e_t1_1_assistant:0'), stopReason: 'function_call' }
    const chat = [asks('a'), note as Message, does('e_t1_1_assistant:1')]
    expect(lines([...chat, asks('b')], true)).toEqual([])
  })

  it('keeps the one of a turn that failed or was stopped while it is tried again', () => {
    const note = { ...says('note'), stopReason: 'function_call' } as Message
    for (const end of [
      { id: 'x', role: 'system', kind: 'turn-failure' },
      { id: 'e_t1_stopped', role: 'system', kind: 'notice' },
    ]) {
      const chat = [asks('a'), note, does('c1'), end as Message]
      expect(lines(chat, true)).toEqual(['note: c1'])
      expect(lines([...chat, does('c2')], true)).toEqual(['note: c1'])
      expect(lines([...chat, does('c2'), says('done')])).toEqual([
        'note: c1',
        'done: c2',
      ])
    }
  })

  it('has none under a reply that was sent back for its form', () => {
    const sent = { ...says('sent'), stopReason: 'end' } as Message
    const chat = [asks('a'), sent, asks('nudge', { validation: true })]
    expect(lines(chat, true)).toEqual([])
    expect(lines([...chat, does('c1')], true)).toEqual([])
  })

  it('keeps the one of a finished answer during `/compact`', () => {
    const done = { ...says('e_t1_1_assistant:0'), stopReason: 'end' } as Message
    const chat = [asks('a'), done]
    expect(lines(chat, true)).toEqual([])
    expect(lines([...chat, asks('c', { command: true })], true)).toEqual([
      'e_t1_1_assistant:0: ',
    ])
  })

  it('starts nothing at `/compact` or a reply sent back, nor at empty words', () => {
    const chat = [
      asks('a'),
      says('one'),
      asks('compact', { command: true }),
      asks('form', { validation: true }),
      says('two'),
      says('calls only', ' '),
    ]
    expect(lines(chat)).toEqual(['two: '])
  })
})
