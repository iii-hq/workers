import { describe, expect, it } from 'vitest'
import {
  appendMessageToConversation,
  mergeHydratedConversation,
} from '@/hooks/use-conversations'
import type { Conversation, FunctionCallMessage } from '@/types/chat'
import { applyEntryUpsert, transcriptToMessages } from './entry-mapper'
import { callKey, rowsNoLongerHeld } from './held-calls'
import type { TranscriptItem } from './types'

const CHAT = 'console-1'

const chat = (over: Partial<Conversation> = {}): Conversation => ({
  id: CHAT,
  title: 'a chat',
  model: 'm',
  messages: [],
  status: 'working',
  hydrated: false,
  createdAt: 1,
  updatedAt: 1,
  ...over,
})

const call = (entry: string, callId = 'fc_1'): TranscriptItem => ({
  entry_id: entry,
  message: {
    role: 'assistant',
    content: [
      {
        type: 'function_call',
        id: callId,
        function_id: 'agent_call',
        arguments: {
          function: 'shell::exec',
          description: 'Run the build again',
          payload: { command: 'npm run build' },
        },
      },
    ],
    stop_reason: 'function_call',
    model: 'm',
    provider: 'p',
    timestamp: 2,
  },
})

const result = (entry: string, callId = 'fc_1'): TranscriptItem => ({
  entry_id: entry,
  message: {
    role: 'function_result',
    function_call_id: callId,
    function_id: 'shell::exec',
    content: [{ type: 'text', text: 'done' }],
    details: null,
    is_error: false,
    timestamp: 3,
  },
})

const said = (entry: string, timestamp = 3): TranscriptItem => ({
  entry_id: entry,
  message: {
    role: 'user',
    content: [{ type: 'text', text: 'and now?' }],
    timestamp,
  },
})

/** The row the page makes when the gate says that a call waits. */
const gateRow = (
  over: Partial<FunctionCallMessage> = {},
): FunctionCallMessage => ({
  id: 'k3j2h1',
  role: 'function-call',
  functionId: 'shell::exec',
  input: { command: 'npm run build' },
  running: false,
  pendingApproval: true,
  functionCallId: 'fc_1',
  sessionId: CHAT,
  createdAt: 4,
  ...over,
})

const rows = (c: Conversation) =>
  c.messages
    .filter((m): m is FunctionCallMessage => m.role === 'function-call')
    .map((m) => ({ id: m.id, waits: m.pendingApproval === true }))

const page = { hasMore: false, oldestEntryId: 'e_1' }

describe('a chat that is opened or read again while a call waits', () => {
  it('shows the call once, waiting, under its own words', () => {
    const c = mergeHydratedConversation(
      chat({ messages: [gateRow()] }),
      [call('e_1')],
      [],
      page,
    )
    expect(rows(c)).toEqual([{ id: 'e_1:0', waits: true }])
    expect(c.messages[0]).toMatchObject({
      description: 'Run the build again',
      running: false,
    })
  })

  it('takes over what the gate says about a folder', () => {
    const filesystemAccess = { requestedRoot: '/work' }
    const c = mergeHydratedConversation(
      chat({ messages: [gateRow({ filesystemAccess, namespace: 'lab' })] }),
      [call('e_1')],
      [],
      page,
    )
    expect(c.messages[0]).toMatchObject({ filesystemAccess, namespace: 'lab' })
  })

  it('keeps the row of a call the page does not have yet', () => {
    const c = mergeHydratedConversation(
      chat({ messages: [gateRow()] }),
      [call('e_1', 'fc_0')],
      [],
      page,
    )
    expect(rows(c)).toEqual([
      { id: 'e_1:0', waits: false },
      { id: 'k3j2h1', waits: true },
    ])
  })

  it('keeps it when a call of the turn before had the same id', () => {
    const c = mergeHydratedConversation(
      chat({ messages: [gateRow()] }),
      [call('e_1'), result('e_2'), said('e_3')],
      [],
      page,
    )
    expect(rows(c)).toEqual([
      { id: 'e_1:0', waits: false },
      { id: 'k3j2h1', waits: true },
    ])
  })

  it('keeps it when another call with the same id was cut off before', () => {
    const c = mergeHydratedConversation(
      chat({ messages: [gateRow({ input: { command: 'npm publish' } })] }),
      [call('e_1'), said('e_2')],
      [],
      page,
    )
    expect(rows(c)).toEqual([
      { id: 'e_1:0', waits: false },
      { id: 'k3j2h1', waits: true },
    ])
  })

  it('goes by the turn the gate names, whatever the clocks say', () => {
    const first = [call('e_t_1_0_assistant'), result('e_t_1_fc_1')]
    const read = (row: FunctionCallMessage, items: TranscriptItem[]) =>
      rows(
        mergeHydratedConversation(chat({ messages: [row] }), items, [], {
          hasMore: false,
          oldestEntryId: 'e_t_1_0_assistant',
        }),
      )
    // The browser that wrote is ahead of the gate.
    expect(
      read(gateRow({ turnId: 't_2' }), [...first, said('e_idem_u', 99)]),
    ).toEqual([
      { id: 'e_t_1_0_assistant:0', waits: false },
      { id: 'k3j2h1', waits: true },
    ])
    // The gate cuts long arguments short.
    expect(
      read(gateRow({ turnId: 't_1', input: { command: 'npm ru…' } }), [
        first[0],
        said('e_idem_u'),
      ]),
    ).toEqual([{ id: 'e_t_1_0_assistant:0', waits: true }])
  })

  it('shows the call once when somebody wrote while it waited', () => {
    const c = mergeHydratedConversation(
      chat({ messages: [gateRow({ createdAt: 2 })] }),
      [call('e_1'), said('e_2')],
      [],
      page,
    )
    expect(rows(c)).toEqual([{ id: 'e_1:0', waits: true }])
  })

  it('shows it once when somebody wrote just before it was held', () => {
    const c = mergeHydratedConversation(
      chat({ messages: [gateRow()] }),
      [call('e_1'), said('e_2')],
      [],
      page,
    )
    expect(rows(c)).toEqual([{ id: 'e_1:0', waits: true }])
  })

  it('does not ask for a call that has its result', () => {
    const c = mergeHydratedConversation(
      chat({ messages: [gateRow()] }),
      [call('e_1'), result('e_2')],
      [],
      page,
    )
    expect(rows(c)).toEqual([{ id: 'e_1:0', waits: false }])
  })

  it('still asks after every further read', () => {
    let c = chat({ messages: [gateRow()] })
    for (let read = 0; read < 3; read++)
      c = mergeHydratedConversation(c, [call('e_1')], [], page)
    expect(rows(c)).toEqual([{ id: 'e_1:0', waits: true }])
  })

  it("leaves it to the gate's list which calls still ask", () => {
    const c = chat({
      messages: [
        gateRow(),
        gateRow({ id: 'k2', functionCallId: 'fc_2', turnId: 't_1' }),
        gateRow({ id: 'k3', sessionId: 'child-1' }),
        gateRow({ id: 'k4', functionCallId: 'fc_4', pendingApproval: false }),
      ],
    })
    const held = (turn: string) => new Map([[callKey(CHAT, 'fc_2'), turn]])
    const over = (turn: string) =>
      rowsNoLongerHeld(c.messages, held(turn), CHAT).map((m) => m.id)
    expect(over('t_1')).toEqual(['k3j2h1', 'k3'])
    // The same id waits, but in a later turn.
    expect(over('t_2')).toEqual(['k3j2h1', 'k2', 'k3'])
  })

  it("keeps a sub-agent's, though a call of this chat has the same id", () => {
    const c = mergeHydratedConversation(
      chat({ messages: [gateRow({ sessionId: 'child-1' })] }),
      [call('e_1')],
      [],
      page,
    )
    expect(rows(c)).toEqual([
      { id: 'e_1:0', waits: false },
      { id: 'k3j2h1', waits: true },
    ])
  })

  it('takes in a result that came before its call', () => {
    const read = (items: TranscriptItem[]) => {
      const before = transcriptToMessages([said('e_0', 1)], CHAT)
      const early = applyEntryUpsert(before, result('e_t_1_fc_1'), {
        sessionId: CHAT,
      })
      expect(rows(chat({ messages: early }))).toHaveLength(1)
      return mergeHydratedConversation(
        chat({ messages: early }),
        [said('e_0', 1), ...items],
        [],
        { hasMore: false, oldestEntryId: 'e_0' },
      ).messages.filter((m) => m.role === 'function-call')
    }
    const first = call('e_t_1_0_assistant')
    const done = { output: { content: [{ type: 'text', text: 'done' }] } }
    const input = { command: 'npm run build' }
    for (const items of [[first], [first, result('e_t_1_fc_1')]]) {
      const [row, more] = read(items)
      expect(row).toMatchObject({ id: 'e_t_1_0_assistant:0', input, ...done })
      expect(more).toBeUndefined()
    }
    // The next turn uses the id again: its call has no result yet.
    const [row, next, more] = read([
      first,
      result('e_t_1_fc_1'),
      said('e_1'),
      call('e_t_2_0_assistant'),
    ])
    expect(row).toMatchObject(done)
    expect(next).toMatchObject({ id: 'e_t_2_0_assistant:0' })
    expect(next).not.toHaveProperty('output')
    expect(more).toBeUndefined()
  })

  it('drops the row of a call that was decided and has its result', () => {
    const c = mergeHydratedConversation(
      chat({ messages: [gateRow({ pendingApproval: false, running: true })] }),
      [call('e_1'), result('e_2')],
      [],
      page,
    )
    expect(rows(c)).toEqual([{ id: 'e_1:0', waits: false }])
  })
})

describe("the gate's word about a call, live", () => {
  /** The reply is in, but the chat hasn't drawn it when the gate speaks. */
  it('lands on the row the reply has made meanwhile', () => {
    const c = appendMessageToConversation(
      chat({
        messages: applyEntryUpsert([], call('e_1'), {
          sessionId: CHAT,
          working: true,
        }),
      }),
      gateRow(),
    )
    expect(rows(c)).toEqual([{ id: 'e_1:0', waits: true }])
    expect(c.messages[0]).toMatchObject({ running: false })
  })

  it('makes one row when it comes twice, and the reply takes it over', () => {
    let c = appendMessageToConversation(chat(), gateRow())
    c = appendMessageToConversation(c, gateRow({ id: 'k3j2h2' }))
    expect(rows(c)).toEqual([{ id: 'k3j2h1', waits: true }])
    c = {
      ...c,
      messages: applyEntryUpsert(c.messages, call('e_1'), { sessionId: CHAT }),
    }
    expect(rows(c)).toEqual([{ id: 'e_1:0', waits: true }])
  })

  it("does not land on a sub-agent's older call that was decided", () => {
    const child = { sessionId: 'child-1', input: { command: 'one' } }
    const c = chat({
      messages: [gateRow({ ...child, pendingApproval: false, running: true })],
    })
    const next = (command: string) =>
      rows(
        appendMessageToConversation(
          c,
          gateRow({ ...child, id: 'k3j2h2', input: { command } }),
        ),
      )
    expect(next('two')).toEqual([
      { id: 'k3j2h1', waits: false },
      { id: 'k3j2h2', waits: true },
    ])
    // The same call, asking for a folder now.
    expect(next('one')).toEqual([{ id: 'k3j2h1', waits: true }])
  })

  it("does not land on a sub-agent's call of an earlier turn that still asks", () => {
    const child = { sessionId: 'child-1', turnId: 't_1' }
    const c = appendMessageToConversation(
      chat({ messages: [gateRow(child)] }),
      gateRow({
        ...child,
        id: 'k3j2h2',
        turnId: 't_2',
        input: { command: 'npm publish' },
      }),
    )
    expect(rows(c)).toEqual([
      { id: 'k3j2h1', waits: true },
      { id: 'k3j2h2', waits: true },
    ])
    expect(c.messages[1]).toMatchObject({ input: { command: 'npm publish' } })
  })

  it('comes too late when the call has its result', () => {
    const c = appendMessageToConversation(
      chat({
        messages: transcriptToMessages([call('e_1'), result('e_2')], CHAT),
      }),
      gateRow(),
    )
    expect(rows(c)).toEqual([{ id: 'e_1:0', waits: false }])
  })

  it('gets a row of its own beside a finished call with the same id', () => {
    const c = appendMessageToConversation(
      chat({
        messages: transcriptToMessages(
          [call('e_1'), result('e_2'), said('e_3')],
          CHAT,
        ),
      }),
      gateRow(),
    )
    expect(rows(c)).toEqual([
      { id: 'e_1:0', waits: false },
      { id: 'k3j2h1', waits: true },
    ])
  })
})

describe('the request that will run, where it is not what the agent wrote', () => {
  const sent = { command: 'npm run build', fs_scope: { root: '/work' } }
  const held = gateRow({ input: sent, inputExcerpt: true })
  const request = (c: Conversation) =>
    c.messages.find((m): m is FunctionCallMessage => m.role === 'function-call')
      ?.input

  it('is on the row when the gate speaks after the reply', () => {
    const live = chat({
      messages: applyEntryUpsert([], call('e_1'), { sessionId: CHAT }),
    })
    expect(request(appendMessageToConversation(live, held))).toEqual(sent)
  })

  it('stays when the reply, or a read of it, comes after the gate', () => {
    const waiting = appendMessageToConversation(chat(), held)
    const upserted = applyEntryUpsert(waiting.messages, call('e_1'), {
      sessionId: CHAT,
    })
    expect(request(chat({ messages: upserted }))).toEqual(sent)
    const read = mergeHydratedConversation(waiting, [call('e_1')], [], page)
    expect(request(read)).toEqual(sent)
    const again = mergeHydratedConversation(read, [call('e_1')], [], page)
    expect(rows(again)).toEqual(rows(read))
    expect(request(again)).toEqual(sent)
  })
})

describe('the hold an answer names', () => {
  const at = (c: Conversation) =>
    c.messages.map((m) => m.role === 'function-call' && m.pendingAt)

  it("is the gate's newest, whichever way it reached the row", () => {
    const reply = applyEntryUpsert([], call('e_1'), { sessionId: CHAT })
    let c = appendMessageToConversation(
      chat({ messages: reply }),
      gateRow({ pendingAt: 4 }),
    )
    expect(at(c)).toEqual([4])
    // Held again, for a folder it reached.
    c = appendMessageToConversation(c, gateRow({ id: 'k2', pendingAt: 9 }))
    expect(at(c)).toEqual([9])
    // A revision of the reply, and a read of it.
    c = {
      ...c,
      messages: applyEntryUpsert(c.messages, call('e_1'), { sessionId: CHAT }),
    }
    expect(at(c)).toEqual([9])
    expect(
      at(mergeHydratedConversation(c, [call('e_1')], [], page)),
    ).toEqual([9])
  })

  it('stays when the reply comes after the gate', () => {
    const waiting = appendMessageToConversation(
      chat(),
      gateRow({ pendingAt: 4 }),
    )
    const read = mergeHydratedConversation(waiting, [call('e_1')], [], page)
    expect(at(read)).toEqual([4])
  })
})
