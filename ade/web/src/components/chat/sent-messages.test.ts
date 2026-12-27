import { describe, expect, it } from 'vitest'
import {
  assistantCopyText,
  functionCallsByAssistant,
} from '@/lib/function-call-copy'
import {
  SEND_MESSAGE_ID,
  transcriptToMessages,
} from '@/lib/sessions/entry-mapper'
import type { TranscriptItem } from '@/lib/sessions/types'
import type { FunctionCallMessage, Message } from '@/types/chat'
import { functionCallGroups } from './function-call-groups'
import { withSentInPlace } from './sent-messages'
import { deriveTurnVisualState } from './turn-visual-state'

const DRAFT = '# Draft\n\n```ts\nretry(3)\n```'

const reply = (
  entryId: string,
  content: unknown[],
  sentBy?: string | null,
): TranscriptItem =>
  ({
    entry_id: entryId,
    ...(sentBy ? { origin: { turn_id: 't', call_id: sentBy } } : {}),
    message: {
      role: 'assistant',
      content,
      stop_reason: 'function_call',
      ...(sentBy !== undefined ? { native_stop_reason: SEND_MESSAGE_ID } : {}),
      model: 'm',
      provider: 'p',
      timestamp: 1,
    },
  }) as unknown as TranscriptItem

const call = (id: string, functionId: string, args: unknown = {}) => ({
  type: 'function_call',
  id,
  function_id: functionId,
  arguments: args,
})

const result = (
  id: string,
  functionId: string,
  isError = false,
): TranscriptItem =>
  ({
    entry_id: `r_${id}`,
    message: {
      role: 'function_result',
      function_call_id: id,
      function_id: functionId,
      content: [{ type: 'text', text: isError ? 'denied' : 'shown' }],
      details: null,
      is_error: isError,
      timestamp: 2,
    },
  }) as unknown as TranscriptItem

/** A stored message; `callId` is null for an agent of another harness. */
const sent = (entryId: string, callId: string | null, text = DRAFT) =>
  reply(entryId, [{ type: 'text', text }], callId)

const sending = [
  reply('e1', [call('c1', 'shell::exec')]),
  result('c1', 'shell::exec'),
  reply('e2', [
    call('c2', 'agent_call', {
      function: SEND_MESSAGE_ID,
      description: 'Show the draft',
      payload: { message: DRAFT },
    }),
  ]),
]

describe('harness::message in the transcript', () => {
  it('shows as a message of its own between the steps, never as a step', () => {
    const messages = withSentInPlace(
      transcriptToMessages([
        ...sending,
        sent('e3', 'c2'),
        result('c2', SEND_MESSAGE_ID),
        reply('e4', [call('c4', 'shell::exec')]),
        result('c4', 'shell::exec'),
      ]),
    )
    const rows = functionCallGroups(messages)
    expect(rows.map((row) => row.kind)).toEqual([
      'function-call-group',
      'message',
      'function-call-group',
    ])
    expect(rows[1]).toMatchObject({
      message: { content: DRAFT, sent: { callId: 'c2' } },
    })
    // Not the summary of the steps before it, which a view may fold.
    expect(rows[0]).not.toHaveProperty('summary.id')
  })

  it('keeps the call on show while it runs, waits or failed', () => {
    const row = (m: Partial<FunctionCallMessage>): Message => ({
      id: 'c',
      role: 'function-call',
      functionId: SEND_MESSAGE_ID,
      input: {},
      createdAt: 0,
      ...m,
    })
    const shown: Message = {
      id: 's',
      role: 'assistant',
      content: DRAFT,
      sent: { callId: 'c' },
      createdAt: 0,
    }
    for (const kept of [
      { pendingApproval: true },
      { resultEntryId: 'r', failed: true, unloaded: true },
      { output: { error: { message: 'denied' } } },
    ]) {
      const messages = [row({ functionCallId: 'c', ...kept }), shown]
      expect(withSentInPlace(messages)).toEqual(messages)
    }
    // Running and nothing sent yet, beside an earlier message.
    const running = [shown, row({ functionCallId: 'c2', running: true })]
    expect(withSentInPlace(running)).toEqual(running)
  })

  it("leaves out another harness's call only once its text is on show", () => {
    const named = reply('e1', [
      call('c1', 'agent_call', {
        function: 'iii-chat::harness::message',
        payload: { message: DRAFT },
      }),
    ])
    const wrapped = reply('e1', [
      call('c1', 'agent_call', {
        function: 'iii-chat::iii_call',
        payload: { function: SEND_MESSAGE_ID, payload: { message: DRAFT } },
      }),
    ])
    for (const calling of [named, wrapped]) {
      // Its answer can be that the call still waits for the person.
      const waiting = [calling, result('c1', 'iii-chat::iii_call')]
      expect(withSentInPlace(transcriptToMessages(waiting))).toMatchObject([
        { role: 'function-call' },
      ])
      expect(
        withSentInPlace(transcriptToMessages([...waiting, sent('e2', null)])),
      ).toMatchObject([{ role: 'assistant', content: DRAFT }])
    }
  })

  it('stands where its call was, above a question asked with it', () => {
    const second = '# Draft 2'
    const messages = (known: boolean) => {
      const items = [
        reply('e1', [
          call('c1', SEND_MESSAGE_ID, known ? { message: DRAFT } : {}),
          call('c2', 'shell::exec'),
          call('c3', SEND_MESSAGE_ID, known ? { message: second } : {}),
          call('c4', 'harness::ask'),
        ]),
        sent('e2', 'c1'),
        result('c1', SEND_MESSAGE_ID),
        result('c2', 'shell::exec'),
        sent('e3', 'c3', second),
        result('c3', SEND_MESSAGE_ID),
        result('c4', 'harness::ask'),
      ]
      return withSentInPlace(transcriptToMessages(items)).map((m) =>
        m.role === 'function-call' ? m.functionId : 'content' in m && m.content,
      )
    }
    const order = [DRAFT, 'shell::exec', second, 'harness::ask']
    expect(messages(true)).toEqual(order)
    // A page of history leaves the arguments out.
    expect(messages(false)).toEqual(order)
  })

  it('the same text in a later turn stays in that turn', () => {
    const turn = (n: number) => [
      {
        entry_id: `u${n}`,
        message: { role: 'user', content: [{ type: 'text', text: 'go' }] },
      } as unknown as TranscriptItem,
      reply(`e${n}`, [call('c1', SEND_MESSAGE_ID, { message: DRAFT })]),
      sent(`s${n}`, 'c1'),
      result('c1', SEND_MESSAGE_ID),
    ]
    const messages = transcriptToMessages([...turn(1), ...turn(2)])
    expect(withSentInPlace(messages).map((m) => m.id)).toEqual([
      'u1',
      's1:0',
      'u2',
      's2:0',
    ])
  })

  it('keeps another call that passes the same text on', () => {
    const messages = transcriptToMessages([
      sent('e1', null),
      reply('e2', [call('c1', 'mail::send', { message: DRAFT })]),
      result('c1', 'mail::send'),
    ])
    expect(withSentInPlace(messages)).toHaveLength(2)
  })

  it('a call beside a sent message still shows as running', () => {
    const messages = transcriptToMessages(
      [
        reply('e1', [
          call('c1', SEND_MESSAGE_ID, { message: DRAFT }),
          call('c2', 'shell::exec'),
        ]),
        sent('e2', 'c1'),
        result('c1', SEND_MESSAGE_ID),
      ],
      's',
      { working: true },
    )
    expect(
      messages.find((m) => m.role === 'function-call' && m.running),
    ).toMatchObject({ functionId: 'shell::exec' })
  })

  it('copies the message alone, without the calls after it', () => {
    const messages = transcriptToMessages([
      sent('e1', null),
      reply('e2', [call('c1', 'shell::exec')]),
      result('c1', 'shell::exec'),
    ])
    const calls = functionCallsByAssistant(messages).get('e1:0') ?? []
    expect(assistantCopyText(DRAFT, calls)).toBe(DRAFT)
  })

  describe("another harness's calls in a page without their arguments", () => {
    const TOOL = `iii-chat::${SEND_MESSAGE_ID}`
    const elided = (item: TranscriptItem): TranscriptItem => ({
      ...item,
      elided: true,
    })
    /** One shortened reply: a call of each function, by its id. */
    const page = (entryId: string, calls: Record<string, string>) =>
      elided(
        reply(
          entryId,
          Object.entries(calls).map(([id, name]) =>
            call(id, 'agent_call', { function: name }),
          ),
        ),
      )
    const shown = (items: TranscriptItem[]) =>
      withSentInPlace(transcriptToMessages(items)).map((m) =>
        m.role === 'function-call' ? m.functionId : 'content' in m && m.content,
      )
    const user = {
      entry_id: 'u',
      message: { role: 'user', content: [{ type: 'text', text: 'go' }] },
    } as unknown as TranscriptItem

    it('pair with the messages of their turn by order', () => {
      expect(
        shown([
          page('e1', { c1: TOOL, c2: 'harness::ask' }),
          sent('s1', null),
          elided(result('c1', TOOL)),
          elided(result('c2', 'harness::ask')),
          page('e2', { c3: TOOL }),
          sent('s2', null, '# Draft 2'),
          elided(result('c3', TOOL)),
          user,
          page('e3', { c4: TOOL }),
          sent('s3', null, '# Draft 3'),
          elided(result('c4', TOOL)),
        ]),
      ).toEqual([DRAFT, 'harness::ask', '# Draft 2', 'go', '# Draft 3'])
    })

    it('stay when one of them sent nothing, or failed', () => {
      // One was answered that it still waits: which one, the page can't say.
      expect(
        shown([
          page('e1', { c1: TOOL, c2: TOOL }),
          sent('s1', null),
          elided(result('c1', TOOL)),
          elided(result('c2', TOOL)),
        ]),
      ).toEqual([TOOL, TOOL, DRAFT])
      expect(
        shown([
          page('e1', { c1: TOOL, c2: TOOL }),
          sent('s1', null),
          elided(result('c1', TOOL, true)),
          elided(result('c2', TOOL)),
        ]),
      ).toEqual([TOOL, DRAFT])
    })

    it('stay beside a call through the general tool, which may have sent it', () => {
      const GENERAL = 'iii-chat::iii_call'
      const turn = (general: boolean) => [
        // Answered that it still waits: it sent nothing.
        page('e1', { c1: TOOL }),
        elided(result('c1', TOOL)),
        page('e2', { c2: GENERAL }),
        sent('s1', null),
        elided(result('c2', GENERAL, !general)),
      ]
      expect(shown(turn(true))).toEqual([TOOL, GENERAL, DRAFT])
      // Only that turn: the next one pairs again.
      expect(
        shown([
          ...turn(true),
          user,
          page('e3', { c3: TOOL }),
          sent('s2', null, '# Draft 2'),
          elided(result('c3', TOOL)),
        ]),
      ).toEqual([TOOL, GENERAL, DRAFT, 'go', '# Draft 2'])
      // One that failed sent nothing.
      expect(shown(turn(false))).toEqual([DRAFT, GENERAL])
    })

    it('never take a message of another turn', () => {
      expect(
        shown([
          page('e1', { c1: TOOL }),
          elided(result('c1', TOOL)),
          user,
          sent('s1', null),
        ]),
      ).toEqual([TOOL, 'go', DRAFT])
    })
  })

  it('leaves no waiting line under a call that runs or waits', () => {
    const messages = transcriptToMessages(
      [
        reply('e1', [
          call('c1', SEND_MESSAGE_ID, { message: DRAFT }),
          call('c2', 'shell::exec'),
        ]),
        sent('e2', 'c1'),
        result('c1', SEND_MESSAGE_ID),
      ],
      's',
      { working: true },
    )
    const waiting = messages.map((m) =>
      m.role === 'function-call' && m.running
        ? { ...m, running: false, pendingApproval: true }
        : m,
    )
    for (const list of [messages, waiting]) {
      expect(deriveTurnVisualState(withSentInPlace(list), true)).toMatchObject({
        phase: 'calling',
        showWaiting: false,
      })
    }
  })
})
