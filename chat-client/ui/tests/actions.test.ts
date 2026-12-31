import { describe, expect, it } from 'vitest'
import type { Conversation, Message } from '../src/api'
import { conversationButtons, conversationMenu, type OnConversation } from '../src/conversation-actions'
import { barOf, comesBack, hasMore, type MessageActions, menuOf, type OnMessage, wordsOf } from '../src/message-actions'
import type { Screen } from '../src/screen'

const actions = { reply: () => {}, unread: () => {} } as unknown as MessageActions
const onMessage = (message: Partial<Message>, on: Partial<OnMessage> = {}) =>
  ({
    message: { text: 'Hello', mine: false, deleted: false, saved: false, ...message },
    canWrite: true,
    actions,
    screen: { outside: false, status: { can: { pins: true } } },
    ...on,
  }) as OnMessage
const ids = (groups: { id: string }[][]) => groups.map((group) => group.map((a) => a.id).join(' '))

describe('the menu of a message', () => {
  it('of somebody else and of one’s own', () => {
    expect(ids(menuOf(onMessage({})))).toEqual(['reply quote forward link copy react', 'save remind pin unread'])
    expect(ids(menuOf(onMessage({ mine: true })))).toEqual([
      'reply quote forward link copy react',
      'save remind pin',
      'edit delete',
    ])
    expect(barOf(onMessage({})).map((a) => a.id)).toEqual(['reply'])
  })
  it('where nothing can be written, and in a thread', () => {
    expect(ids(menuOf(onMessage({ mine: true }, { canWrite: false })))).toEqual(['forward link copy', 'save remind'])
    expect(barOf(onMessage({}, { canWrite: false }))).toEqual([])
    expect(ids(menuOf(onMessage({ text: '' }, { actions: {} as MessageActions })))).toEqual([
      'quote forward link react',
      'save remind pin',
    ])
  })
  it('on a machine that was not let in, and with a server that takes no pins', () => {
    const screen = { outside: true, status: { can: { pins: false } } } as Screen
    expect(ids(menuOf(onMessage({}, { canWrite: false, screen })))).toEqual(['link copy', 'unread'])
    const old = { outside: false, status: { can: { pins: false } } } as Screen
    expect(ids(menuOf(onMessage({ mine: true }, { screen: old })))).toEqual([
      'reply quote forward link copy react',
      'save remind',
      'edit delete',
    ])
  })
  it('of a deleted one has only the link to what stands under it', () => {
    expect(ids(menuOf(onMessage({ mine: true, deleted: true })))).toEqual(['link'])
    expect(barOf(onMessage({ deleted: true }))).toEqual([])
  })
  it('goes to an agent or on the board where there is one, and is deleted last', () => {
    const hands = { ...actions, give: () => {}, ticket: () => {} } as MessageActions
    expect(ids(menuOf(onMessage({ mine: true }, { actions: hands })))).toEqual([
      'reply quote forward link copy react',
      'save remind pin',
      'agent ticket',
      'edit delete',
    ])
    expect(barOf(onMessage({}, { actions: hands })).map((a) => a.id)).toEqual(['reply', 'agent'])
    // An agent answers there; a ticket is made elsewhere.
    expect(ids(menuOf(onMessage({}, { actions: hands, canWrite: false })))).toContain('ticket')
    expect(ids(menuOf(onMessage({ deleted: true }, { actions: hands })))).toEqual(['link'])
  })
  it('may lose its words when it says something without them', () => {
    const m = onMessage({ text: 'Words', files: [], things: [] }).message
    const bare = { ...m, forward: null, ask: null, voice: null } as Message
    expect(hasMore(bare)).toBe(false)
    for (const more of [{ forward: {} }, { ask: {} }, { voice: {} }, { things: [{}] }, { files: [{}] }])
      expect(hasMore({ ...bare, ...more } as Message)).toBe(true)
  })
  it('goes back into the field only when nothing of it is lost there', () => {
    const waits = { text: 'Words', files: [], things: [{}], ask: {}, voice: null } as unknown as Message
    expect(comesBack(waits)).toBe(true)
    expect(comesBack({ ...waits, voice: {} } as Message)).toBe(false)
    expect(comesBack({ ...waits, files: [{}] } as Message)).toBe(false)
  })
  it('copies what was passed on without the marks of a quote', () => {
    const forward = { note: 'Look', text: 'We start on Monday.' }
    expect(wordsOf({ text: 'Look\n\n> We start on Monday.', forward } as Message)).toBe('Look\n\nWe start on Monday.')
    expect(wordsOf({ text: '> Hi', forward: { note: '', text: 'Hi' } } as Message)).toBe('Hi')
  })
})

describe('the menu of a conversation', () => {
  const screen = { outside: false, narrow: false, status: { online: true } } as Screen
  const on = (c: Partial<Conversation>, more: Partial<OnConversation> = {}) =>
    ({ conversation: { kind: 'open', member: true, unread: 0, pins: 0, ...c }, screen, ...more }) as OnConversation
  const buttons = (o: OnConversation) => conversationButtons(o).map((a) => a.button?.(o))

  it('of a channel, of the one everyone is in, and of a direct message', () => {
    expect(ids(conversationMenu(on({})))).toEqual(['star section notifications link', 'rename leave'])
    expect(ids(conversationMenu(on({ unread: 2 })))).toEqual(['read star section notifications link', 'rename leave'])
    expect(ids(conversationMenu(on({ archived: true })))).toEqual(['star section notifications link'])
    for (const c of [{ main: true }, { kind: 'direct' as const }]) {
      expect(ids(conversationMenu(on(c)))).toEqual(['star section notifications link'])
      expect(buttons(on(c))).toEqual([])
    }
  })
  it('in the header it leads to the details, the people and the pins', () => {
    const people = [{ name: 'ana' }, { name: 'bia' }, { name: 'caio' }] as Conversation['people']
    const first = (c: Partial<Conversation>) =>
      ids(conversationMenu(on({ people, ...c }, { open: true, screen: { ...screen, me: people[0] } as Screen })))[0]
    expect(first({ pins: 2 })).toBe('details people pins')
    expect(first({})).toBe('details people')
    expect(first({ kind: 'direct' })).toBe('details people')
    expect(first({ kind: 'direct', people: people.slice(0, 2) })).toBe('details person')
    expect(first({ kind: 'direct', people: people.slice(0, 1) })).toBe('details')
  })
  it('only its link where one is not in, or this machine is not', () => {
    expect(ids(conversationMenu(on({ member: false })))).toEqual(['link'])
    expect(ids(conversationMenu(on({}, { screen: { ...screen, outside: true } })))).toEqual(['link'])
    expect(buttons(on({ member: false }))).toEqual([])
  })
  it('a channel can be left and archived from its details, an archived one only restored', () => {
    expect(buttons(on({}))).toEqual(['Leave channel', 'Archive channel'])
    expect(buttons(on({ archived: true }))).toEqual(['Restore channel'])
  })
})
