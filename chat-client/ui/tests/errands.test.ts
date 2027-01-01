import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Message } from '../src/api'
import { answersIn, chatOpener, Errands, titleOf } from '../src/errands'

beforeEach(() => void vi.useFakeTimers())
afterEach(() => void vi.useRealTimers())

const setup = () => {
  const turns: Record<string, unknown> = {}
  const asked: string[] = []
  const iii = {
    call: async (name: string, { session_id }: { session_id: string }) => {
      asked.push(`${name} ${session_id}`)
      if (turns[session_id] === undefined) throw new Error('away')
      return turns[session_id]
    },
  }
  /** What waits for the person, by its place. */
  const waits: { id: string; by: string; conversation: string; thread: string | null }[] = []
  const call = async (_: string, { conversation, thread = null }: { conversation: string; thread?: string }) => ({
    held: waits.filter((h) => h.conversation === conversation && h.thread === thread),
  })
  const errands = new Errands({ iii, call } as never)
  const add = (session: string, thread: string | null = null, name = 'Your agent') =>
    errands.add({ session, name, conversation: 'c', thread, before: waits.map((h) => h.id) })
  /** The event says only where something changed. */
  const told = (thread: string | null = null) => errands.hear({ conversation: 'c', thread })
  const writes = (id: string, thread: string | null = null, by = 'Your agent') => {
    waits.push({ id, by, conversation: 'c', thread })
    return told(thread)
  }
  const goes = (id: string) => {
    const [{ thread }] = waits.splice(
      waits.findIndex((h) => h.id === id),
      1,
    )
    return told(thread)
  }
  const states = () => errands.all().map((e) => `${e.session} ${e.state}`)
  return { errands, turns, asked, add, writes, goes, told, states }
}

describe('what an agent was given', () => {
  it('is answered where the message stands: in its thread, when it has one', () => {
    expect(answersIn({ id: 'm', thread: null, replies: null })).toBeNull()
    expect(answersIn({ id: 'm', thread: null, replies: { count: 1 } })).toBe('m')
    expect(answersIn({ id: 'm', thread: 'r', replies: null })).toBe('r')
  })

  it('is done once words wait in its place, the first one first', async () => {
    const { errands, add, writes, states } = setup()
    add('a')
    add('b')
    add('t', 'r')
    await writes('1', 'other')
    expect(states()).toEqual(['a works', 'b works', 't works'])
    await writes('2')
    expect(states()).toEqual(['a wrote', 'b works', 't works'])
    await writes('3', 'r')
    expect(states()).toEqual(['a wrote', 'b works', 't wrote'])
    errands.forget('a')
    expect(states()).toEqual(['b works', 't wrote'])
  })

  it('goes on while the text of another is sent or dropped, and its failure is still told', async () => {
    const { turns, add, writes, goes, told, states } = setup()
    await writes('old')
    add('a')
    await told()
    expect(states()).toEqual(['a works'])
    add('b')
    await writes('1')
    expect(states()).toEqual(['a wrote', 'b works'])
    await goes('1')
    await goes('old')
    expect(states()).toEqual(['a wrote', 'b works'])
    turns.b = { status: 'failed' }
    await vi.advanceTimersByTimeAsync(7_000)
    expect(states()).toEqual(['a wrote', 'b failed'])
  })

  it('is the one whose name is on the words, whichever was asked first', async () => {
    const { add, writes, states } = setup()
    add('a')
    add('n', null, 'Release notes')
    await writes('1', null, 'Release notes')
    expect(states()).toEqual(['a works', 'n wrote'])
  })

  it('says when the agent ended without an answer, and never while it may go on', async () => {
    const { turns, add, states, asked } = setup()
    for (const id of ['done', 'failed', 'waits', 'asks', 'away']) add(id)
    turns.done = { status: 'completed' }
    turns.failed = { status: 'failed' }
    turns.waits = { status: 'completed', observing: true }
    turns.asks = { status: 'completed', open_asks: 1 }
    await vi.advanceTimersByTimeAsync(7_000)
    expect(states()).toEqual(['done done', 'failed failed', 'waits works', 'asks works', 'away works'])
    const before = asked.length
    turns.waits = turns.asks = turns.away = { status: 'completed' }
    await vi.advanceTimersByTimeAsync(7_000)
    expect(asked.length).toBeGreaterThan(before)
    expect(states().every((s) => !s.endsWith('works'))).toBe(true)
    // Nobody works any more: nobody is asked.
    const after = asked.length
    await vi.advanceTimersByTimeAsync(60_000)
    expect(asked).toHaveLength(after)
  })

  it('counts words that came while it was looked at', async () => {
    const { turns, add, writes, states } = setup()
    add('a')
    turns.a = { status: 'completed' }
    await vi.advanceTimersByTimeAsync(5_100)
    void writes('1')
    await vi.advanceTimersByTimeAsync(3_000)
    expect(states()).toEqual(['a wrote'])
  })
})

describe('the chat of an agent', () => {
  const host = () => ({
    panels: { openScreen: vi.fn() },
    chat: { openConversation: vi.fn(), selectConversation: vi.fn() },
  })
  const open = (h: object, hash = '#/') => chatOpener(h as never, hash)

  it('is opened beside the page, in the column that shows one already', () => {
    const h = host()
    open(h)?.('s1')
    expect(h.panels.openScreen).toHaveBeenCalledWith({
      screen: 'chat:s1',
      relativeTo: 'ext:chat-client',
      direction: 'right',
      reuseBeside: true,
    })
    expect(h.chat.openConversation).not.toHaveBeenCalled()
  })
  it('is opened as an older ADE can', () => {
    const { chat } = host()
    open({ chat })?.('s1')
    expect(chat.openConversation).toHaveBeenCalledWith('s1')
    open({ chat: { selectConversation: chat.selectConversation } })?.('s2')
    expect(chat.selectConversation).toHaveBeenCalledWith('s2')
  })
  it('has no button where nothing would open', () => {
    expect(open({})).toBeNull()
    expect(open(host(), '#/worker/chat-client/chat-client')).toBeNull()
  })
})

describe('the title of a ticket', () => {
  const title = (text: string) => titleOf({ text, forwarded: null, app: null } as unknown as Message)
  it('is the first line with words, without its marks, and not longer than the worker takes', () => {
    expect(title('\n**Fix** the prices\nToday')).toBe('Fix the prices')
    expect([...title('😀'.repeat(100))]).toHaveLength(80)
    expect(title('')).toBe('')
  })
})
