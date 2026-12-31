import { describe, expect, it } from 'vitest'
import type { Conversation, Message } from '../src/api'
import { conversationButtons, conversationMenu, type OnConversation } from '../src/conversation-actions'
import { barOf, type MessageActions, menuOf, type OnMessage } from '../src/message-actions'
import type { State } from '../src/model'
import type { Screen } from '../src/screen'
import { VIEWS } from '../src/views'

const actions = { reply: () => {}, unread: () => {} } as unknown as MessageActions
const onMessage = (message: Partial<Message>, on: Partial<OnMessage> = {}) =>
  ({ message: { text: 'Hello', mine: false, ...message }, canWrite: true, actions, ...on }) as OnMessage
const ids = (groups: { id: string }[][]) => groups.map((group) => group.map((a) => a.id).join(' '))

describe('the menu of a message', () => {
  it('of somebody else and of one’s own', () => {
    expect(ids(menuOf(onMessage({})))).toEqual(['react reply copy unread'])
    expect(ids(menuOf(onMessage({ mine: true })))).toEqual(['react reply copy', 'edit delete'])
    expect(barOf(onMessage({})).map((a) => a.id)).toEqual(['reply'])
  })
  it('where nothing can be written, and in a thread', () => {
    expect(ids(menuOf(onMessage({ mine: true }, { canWrite: false })))).toEqual(['copy'])
    expect(barOf(onMessage({}, { canWrite: false }))).toEqual([])
    expect(ids(menuOf(onMessage({ text: '' }, { actions: {} as MessageActions })))).toEqual(['react'])
  })
})

describe('the menu of a conversation', () => {
  const screen = { outside: false, narrow: false, status: { online: true } } as Screen
  const on = (c: Partial<Conversation>, more: Partial<OnConversation> = {}) =>
    ({ conversation: { kind: 'open', member: true, unread: 0, pins: 0, ...c }, screen, ...more }) as OnConversation
  const buttons = (o: OnConversation) => conversationButtons(o).map((a) => a.button?.(o))

  it('of a channel, of the one everyone is in, and of a direct message', () => {
    expect(ids(conversationMenu(on({})))).toEqual(['star section notifications', 'leave'])
    expect(ids(conversationMenu(on({ unread: 2 })))).toEqual(['read star section notifications', 'leave'])
    for (const c of [{ main: true }, { kind: 'direct' as const }]) {
      expect(ids(conversationMenu(on(c)))).toEqual(['star section notifications'])
      expect(buttons(on(c))).toEqual([])
    }
  })
  it('in the header it leads to the details, and on a phone to the pins', () => {
    expect(ids(conversationMenu(on({ pins: 2 }, { open: true })))[0]).toBe('details')
    const phone = { open: true, screen: { ...screen, narrow: true } }
    expect(ids(conversationMenu(on({ pins: 2 }, phone)))[0]).toBe('details pins')
    expect(ids(conversationMenu(on({}, phone)))[0]).toBe('details')
  })
  it('nothing of one’s own where one is not in, or this machine is not', () => {
    expect(conversationMenu(on({ member: false }))).toEqual([])
    expect(conversationMenu(on({}, { screen: { ...screen, outside: true } }))).toEqual([])
    expect(buttons(on({ member: false }))).toEqual([])
  })
  it('a channel can be left and archived from its details, an archived one only restored', () => {
    expect(buttons(on({}))).toEqual(['Leave channel', 'Archive channel'])
    expect(buttons(on({ archived: true }))).toEqual(['Restore channel'])
  })
})

it('threads are listed once there is one, with what is new in them', () => {
  const state = (mine: unknown[]) => ({ mine }) as unknown as State
  const threads = VIEWS.find((view) => view.id === 'threads')
  expect(threads?.when(state([]))).toBe(false)
  const thread = (unread: number, muted = false) => ({ muted, message: { replies: { unread } } })
  expect(threads?.when(state([thread(0)]))).toBe(true)
  expect(threads?.count(state([thread(2), thread(1), thread(4, true)]))).toBe(3)
})
