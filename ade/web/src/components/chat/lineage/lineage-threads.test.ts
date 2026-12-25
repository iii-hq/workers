import { describe, expect, it } from 'vitest'
import { SIDE_CHAT_KEY, type SideChatRow } from '@/lib/chat-aside'
import type { Conversation } from '@/types/chat'
import { lineageOf, lineageThreads } from './lineage-threads'
import { deriveLineage, lineageRowKind, lineageRows } from './lineage-tree'

function chat(id: string, extra: Partial<Conversation> = {}): Conversation {
  return {
    id,
    title: id,
    model: null,
    messages: [],
    status: 'done',
    createdAt: 10,
    updatedAt: 50,
    ...extra,
  }
}
const sideOf = (main: string) => ({
  sessionMetadata: { [SIDE_CHAT_KEY]: main },
})
const sideRow = (id: string): SideChatRow => ({
  id,
  title: id,
  messageCount: 2,
  createdAt: 1,
  updatedAt: 1,
  running: false,
})
const input = (
  others: Conversation[],
  extra: Partial<Parameters<typeof lineageThreads>[0]> = {},
) => ({
  conversation: chat('main'),
  conversations: others,
  connectionState: 'connected' as const,
  ...extra,
})
/** `kind:id` with its depth. */
const drawn = (value: ReturnType<typeof input>) => {
  const lineage = deriveLineage(value)
  return lineageRows(lineage.rows).map(
    (row) => `${row.depth} ${lineageRowKind(lineage, row)}:${row.threadId}`,
  )
}
const thread = (
  extra: Partial<Conversation>,
  connectionState: 'connected' | 'disconnected' = 'connected',
) =>
  lineageThreads(
    input([chat('a', { parentId: 'main', ...extra })], { connectionState }),
  )[1]

describe('lineageOf', () => {
  it('names the source of a side chat, a fork and a sub-agent', () => {
    expect(lineageOf(chat('a')).parentThreadId).toBeNull()
    expect(lineageOf(chat('a', { parentId: 'a' })).parentThreadId).toBeNull()
    expect(lineageOf(chat('a', { parentId: 'p' }))).toEqual({
      parentThreadId: 'p',
      relationshipToParent: 'subagent',
    })
    // A fork copies the spawn link, and a side chat is forked too.
    expect(lineageOf(chat('a', { parentId: 'p', forkedFrom: 'f' }))).toEqual({
      parentThreadId: 'f',
      relationshipToParent: 'fork',
    })
    expect(lineageOf(chat('a', { forkedFrom: 'm', ...sideOf('m') }))).toEqual({
      parentThreadId: 'm',
      relationshipToParent: 'fork',
      sideChat: true,
    })
  })
})

describe('the chats of a family', () => {
  it.each([
    ['a sub-agent', { parentId: 'source' }],
    ['a fork', { forkedFrom: 'source' }],
    ['a side chat', sideOf('source')],
  ])('has the source of %s as its parent, loaded or not', (_name, link) => {
    const conversation = chat('main', link)
    expect(drawn(input([], { conversation }))).toEqual(['1 parent:source'])
    expect(drawn(input([chat('source')], { conversation }))).toEqual([
      '1 parent:source',
    ])
  })

  it('counts what the chat led to, nested ones too, and not its parent', () => {
    const lineage = deriveLineage(
      input(
        [
          chat('source'),
          chat('fork', { forkedFrom: 'main' }),
          chat('agent', { parentId: 'main' }),
          chat('nested', { parentId: 'agent' }),
        ],
        { conversation: chat('main', { parentId: 'source' }) },
      ),
    )
    expect(lineage.rows[0]?.threadId).toBe('source')
    expect(lineage.total).toBe(3)
  })

  it('draws side chats only where the engine has them, as the pane lists them', () => {
    const others = [
      chat('side', sideOf('main')),
      chat('agent', { parentId: 'main' }),
      chat('deep', sideOf('agent')),
      chat('decision', {
        sessionMetadata: { [SIDE_CHAT_KEY]: 'agent', side_chat_question: 'q' },
      }),
    ]
    expect(drawn(input(others))).toEqual(['1 subagent:agent'])
    // Not in the pane's rows (being deleted): not here either.
    expect(drawn(input(others, { sideChats: [] }))).toEqual([
      '1 subagent:agent',
      '2 side:deep',
    ])
    expect(drawn(input(others, { sideChats: [sideRow('side')] }))).toContain(
      '1 side:side',
    )
  })

  it('adds the sub-agents only the engine knows, once', () => {
    const item = (session_id: string, status: string) => ({
      session_id,
      title: `Title ${session_id}`,
      display: 'Explore',
      status,
      started_at_ms: 5,
      ended_at_ms: 9,
    })
    const threads = lineageThreads(
      input([chat('known', { parentId: 'main' })], {
        engineSubagents: [
          item('known', 'done'),
          item('far', 'running'),
          item('gone', 'cancelled'),
        ],
      }),
    )
    expect(threads.map(({ id }) => id)).toEqual([
      'main',
      'known',
      'far',
      'gone',
    ])
    expect(threads[2]).toMatchObject({
      name: 'Explore',
      status: 'running',
    })
    expect(threads[3]?.status).toBe('interrupted')
  })

  it('keeps the fork of a deleted sub-agent, which the engine still counts here', () => {
    const orphan = chat('orphan', { parentId: 'main', forkedFrom: 'deleted' })
    const engineSubagents = [
      { session_id: 'orphan', title: 'o', status: 'done', started_at_ms: 1 },
    ]
    expect(drawn(input([orphan], { engineSubagents }))).toEqual([
      '1 fork:orphan',
    ])
  })

  it('lists an agent that was just created as the engine has it', () => {
    const engineSubagents = [
      {
        session_id: 'new',
        title: 'Reader',
        status: 'running',
        started_at_ms: 1,
      },
    ]
    const known = (extra: Partial<Conversation>) =>
      input([chat('new', { status: 'idle', ...extra })], { engineSubagents })
    expect(drawn(known({}))).toEqual(['1 subagent:new'])
    expect(lineageThreads(known({}))[1]).toMatchObject({
      title: 'Reader',
      status: 'running',
    })
    // Nobody started it, by its own metadata.
    expect(drawn(known({ hierarchyResolved: true }))).toEqual([])
  })

  it('keeps a fork under its source that only the engine knows', () => {
    const fork = chat('fork', { parentId: 'main', forkedFrom: 'far' })
    const engineSubagents = ['far', 'fork'].map((session_id) => ({
      session_id,
      title: session_id,
      status: 'done',
      started_at_ms: 1,
    }))
    expect(drawn(input([fork], { engineSubagents }))).toEqual([
      '1 subagent:far',
      '2 fork:fork',
    ])
  })
})

describe('the state of a chat, in the words of the lineage', () => {
  it('calls a sub-agent whose model is writing running, a parked one waiting', () => {
    const status = (statusReason: string) =>
      thread({ status: 'working', statusReason })?.status
    expect(status('waiting for gpt-6.3-astra')).toBe('running')
    expect(status('waiting for pending calls')).toBe('waiting')
    // Stop was pressed; the turn has not ended yet.
    expect(status('stopping')).toBe('running')
    expect(thread({ status: 'idle' })?.status).toBe('pending')
    expect(thread({ status: 'error' })?.status).toBe('failed')
    expect(thread({ statusReason: 'stopped' })?.status).toBe('interrupted')
    expect(thread({ status: 'working' }, 'disconnected')?.status).toBe(
      'disconnected',
    )
  })

  it('keeps one that asked a question waiting until it is answered', () => {
    expect(thread({ statusReason: 'awaiting answer' })?.status).toBe('waiting')
  })

  it('calls a fork idle until its first turn', () => {
    const fork = (status: Conversation['status']) =>
      thread({ parentId: undefined, forkedFrom: 'main', status })?.status
    expect(fork('idle')).toBe('idle')
    expect(fork('done')).toBe('completed')
  })
})
