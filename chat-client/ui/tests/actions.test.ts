import { describe, expect, it } from 'vitest'
import type { Conversation, Message } from '../src/api'
import { conversationMenu, type OnConversation } from '../src/conversation-actions'
import { barOf, type MessageActions, menuOf, type OnMessage } from '../src/message-actions'
import type { Screen } from '../src/screen'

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

it('a channel of one’s own can be left and archived, an archived one only restored', () => {
  const screen = { outside: false, status: { online: true } } as Screen
  const on = (c: Partial<Conversation>) =>
    ({ conversation: { kind: 'open', member: true, ...c }, screen }) as OnConversation
  expect(ids(conversationMenu(on({})))).toEqual(['leave archive'])
  const archived = conversationMenu(on({ archived: true })).flat()
  expect(archived.map((a) => a.label(on({ archived: true })))).toEqual(['Restore channel'])
  for (const c of [{ main: true }, { member: false }, { kind: 'direct' as const }]) {
    expect(conversationMenu(on(c))).toEqual([])
  }
  expect(conversationMenu({ ...on({}), screen: { ...screen, outside: true } })).toEqual([])
})
