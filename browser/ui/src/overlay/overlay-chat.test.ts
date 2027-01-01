import { describe, expect, it } from 'vitest'
import type { ChatPath, ChatPaths } from '../lib/chat-paths'
import { handoffKey, readBrowserSessions } from '../lib/handoffs'
import { forgetTabChat, noteTabChats, tabChats, tabListRead } from '../lib/tab-chats'
import { asksAnew, deckOrder, isOtherChats } from './overlay-chat'

const CHATS = new Map([
  ['b1', 'A'],
  ['b2', 'B'],
  ['b4', 'A'],
])

const alone = { above: [], as: null }
const PATHS: ChatPaths = new Map<string, ChatPath>([
  ['A', alone],
  ['B', alone],
  ['agent', { above: ['A'], as: 'sub-agent' }],
])

describe('the preview deck', () => {
  it("counts a sub-agent's card as the chat's, and one not known yet as nobody's", () => {
    const chats = new Map([
      ['b1', 'agent'],
      ['b2', 'new'],
    ])
    expect(isOtherChats('b1', chats, 'A', PATHS)).toBe(false)
    expect(isOtherChats('b1', chats, 'B', PATHS)).toBe(true)
    expect(isOtherChats('b2', chats, 'A', PATHS)).toBe(false)
  })

  it('names the cards of other chats only', () => {
    const others = (chat: string | null) =>
      ['b1', 'b2', 'b3', 'b4'].filter((id) => isOtherChats(id, CHATS, chat, PATHS))
    expect(others('A')).toEqual(['b2'])
    expect(others('C')).toEqual(['b1', 'b2', 'b4'])
    // b3 was opened outside a chat; without one on screen nothing differs.
    expect(others(null)).toEqual([])
  })

  it('keeps the chat on screen in front, newest last', () => {
    const order = ['b1', 'b4', 'b3', 'b2']
    expect(deckOrder(order, CHATS, 'A', PATHS, null)).toEqual(['b2', 'b1', 'b4', 'b3'])
    expect(deckOrder(order, CHATS, 'B', PATHS, null)).toEqual(['b1', 'b4', 'b3', 'b2'])
    expect(deckOrder(order, CHATS, null, PATHS, null)).toEqual(order)
  })

  it('puts a tab that waits for a person before them, whoever opened it', () => {
    const order = ['b2', 'b1', 'b3']
    const asking = new Set(['b2'])
    expect(deckOrder(order, CHATS, 'A', PATHS, null, asking)).toEqual(['b1', 'b3', 'b2'])
    expect(deckOrder(order, CHATS, 'A', PATHS, 'b1', asking)).toEqual(['b3', 'b2', 'b1'])
  })

  it('lets the person bring any card to the front', () => {
    expect(deckOrder(['b1', 'b2'], CHATS, 'A', PATHS, 'b2')).toEqual(['b1', 'b2'])
  })
})

describe('the card the person brought to the front', () => {
  const key = (handoff_id: string) =>
    handoffKey({ handoff_id, instructions: '', confirm_label: '', timestamp: 1 })

  it('gives way to a new request only, also one on the same tab', () => {
    const before = new Set([key('h1'), key('h2')])
    // One of two was answered: nothing new is asked.
    expect(asksAnew(before, [key('h2')])).toBe(false)
    expect(asksAnew(before, [])).toBe(false)
    // One read swapped h1 for h3.
    expect(asksAnew(before, [key('h3'), key('h2')])).toBe(true)
  })
})

describe('whose tab a card shows', () => {
  const session = (session_id: string, conversation_id?: string) => ({
    session_id,
    conversation_id,
    url: '',
    headless: true,
    created_ms: 0,
    last_used_ms: 0,
    console_entries: 0,
  })

  it('is known from the tab list, for tabs older than this console', async () => {
    const iii = { call: async () => ({ sessions: [session('c1', 'B'), session('c2')] }) }
    await readBrowserSessions(iii as never)
    expect(isOtherChats('c1', tabChats(), 'A', PATHS)).toBe(true)
    expect(isOtherChats('c2', tabChats(), 'A', PATHS)).toBe(false)
  })

  it('stays known through a read that began earlier, and goes with the tab', () => {
    noteTabChats([session('c3', 'B')])
    noteTabChats([session('c1', 'B')])
    expect(tabChats().get('c3')).toBe('B')
    forgetTabChat('c3')
    expect(tabChats().has('c3')).toBe(false)
  })

  it('goes with a tab the list leaves out, but not with one newer than the list', () => {
    noteTabChats([session('c4', 'B'), session('c5', 'B')])
    const read = tabListRead()
    noteTabChats([session('c6', 'B')])
    forgetTabChat('c5')
    read([session('c5', 'B'), session('c7', 'A')])
    expect([...tabChats().keys()].sort()).toEqual(['c6', 'c7'])
    tabListRead()([])
    expect(tabChats().size).toBe(0)
  })
})
