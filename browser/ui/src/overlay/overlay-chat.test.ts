import { describe, expect, it } from 'vitest'
import { handoffKey, readBrowserSessions } from '../lib/handoffs'
import { forgetTabChat, noteTabChats, tabChats } from '../lib/tab-chats'
import { asksAnew, deckOrder, isOtherChats } from './overlay-chat'

const CHATS = new Map([
  ['b1', 'A'],
  ['b2', 'B'],
  ['b4', 'A'],
])

describe('the preview deck', () => {
  it('names the cards of other chats only', () => {
    const others = (chat: string | null) =>
      ['b1', 'b2', 'b3', 'b4'].filter((id) => isOtherChats(id, CHATS, chat))
    expect(others('A')).toEqual(['b2'])
    expect(others('C')).toEqual(['b1', 'b2', 'b4'])
    // b3 was opened outside a chat; without one on screen nothing differs.
    expect(others(null)).toEqual([])
  })

  it('keeps the chat on screen in front, newest last', () => {
    const order = ['b1', 'b4', 'b3', 'b2']
    expect(deckOrder(order, CHATS, 'A', null)).toEqual(['b2', 'b1', 'b4', 'b3'])
    expect(deckOrder(order, CHATS, 'B', null)).toEqual(['b1', 'b4', 'b3', 'b2'])
    expect(deckOrder(order, CHATS, null, null)).toEqual(order)
  })

  it('puts a tab that waits for a person before them, whoever opened it', () => {
    const order = ['b2', 'b1', 'b3']
    const asking = new Set(['b2'])
    expect(deckOrder(order, CHATS, 'A', null, asking)).toEqual(['b1', 'b3', 'b2'])
    expect(deckOrder(order, CHATS, 'A', 'b1', asking)).toEqual(['b3', 'b2', 'b1'])
  })

  it('lets the person bring any card to the front', () => {
    expect(deckOrder(['b1', 'b2'], CHATS, 'A', 'b2')).toEqual(['b1', 'b2'])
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
    expect(isOtherChats('c1', tabChats(), 'A')).toBe(true)
    expect(isOtherChats('c2', tabChats(), 'A')).toBe(false)
  })

  it('stays known through a read that began earlier, and goes with the tab', () => {
    noteTabChats([session('c3', 'B')])
    noteTabChats([session('c1', 'B')])
    expect(tabChats().get('c3')).toBe('B')
    forgetTabChat('c3')
    expect(tabChats().has('c3')).toBe(false)
  })
})
