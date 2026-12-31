import { describe, expect, it } from 'vitest'
import type { Conversation, Message } from '../src/api'
import { conversationMenu, type OnConversation } from '../src/conversation-actions'
import { barOf, MESSAGE_ACTIONS, type MessageActions, menuOf, type OnMessage, shownAs } from '../src/message-actions'
import type { State } from '../src/model'
import type { Screen } from '../src/screen'
import { VIEWS } from '../src/views'

const actions = { reply: () => {}, unread: () => {} } as unknown as MessageActions
const onMessage = (message: Partial<Message>, on: Partial<OnMessage> = {}) =>
  ({
    message: { text: 'Hello', mine: false, ...message },
    canWrite: true,
    actions,
    screen: { outside: false },
    ...on,
  }) as OnMessage
const ids = (groups: { id: string }[][]) => groups.map((group) => group.map((a) => a.id).join(' '))

describe('the menu of a message', () => {
  it('of somebody else and of one’s own', () => {
    expect(ids(menuOf(onMessage({})))).toEqual(['react reply save copy remind unread'])
    expect(ids(menuOf(onMessage({ mine: true })))).toEqual(['react reply save copy remind', 'edit delete'])
    expect(barOf(onMessage({})).map((a) => a.id)).toEqual(['reply', 'save'])
  })
  it('where nothing can be written, and in a thread', () => {
    expect(ids(menuOf(onMessage({ mine: true }, { canWrite: false })))).toEqual(['save copy remind'])
    expect(barOf(onMessage({}, { canWrite: false })).map((a) => a.id)).toEqual(['save'])
    expect(ids(menuOf(onMessage({ text: '' }, { actions: {} as MessageActions })))).toEqual(['react save remind'])
    // A machine that was not let in keeps nothing for the person.
    const outside = { outside: true } as Screen
    expect(ids(menuOf(onMessage({}, { canWrite: false, screen: outside })))).toEqual(['copy unread'])
  })
  it('what is saved is taken out by the same button', () => {
    const save = MESSAGE_ACTIONS.find((a) => a.id === 'save')
    if (!save) throw new Error('no such entry')
    expect(shownAs(save, onMessage({ saved: false })).label).toBe('Save for later')
    expect(shownAs(save, onMessage({ saved: true })).label).toBe('Remove from Later')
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

it('threads are listed with what is new in them, on a machine that is not in only once there is one', () => {
  const state = (mine: unknown[], stage = 'ready') => ({ mine, status: { stage, locked: 0 } }) as unknown as State
  const threads = VIEWS.find((view) => view.id === 'threads')
  expect(threads?.when(state([]))).toBe(true)
  expect(threads?.when(state([], 'new_machine'))).toBe(false)
  const thread = (unread: number, muted = false) => ({ muted, message: { replies: { unread } } })
  expect(threads?.when(state([thread(0)]))).toBe(true)
  expect(threads?.count(state([thread(2), thread(1), thread(4, true)]))).toBe(3)
})

it('over the list: unread conversations while there are some, and what waits in Activity and Later', () => {
  const c = (unread: number, more: Partial<Conversation> = {}) => ({ member: true, muted: false, unread, ...more })
  const state = (conversations: unknown[], more: Partial<State> = {}) =>
    ({ mine: [], status: { stage: 'ready' }, activity: 0, due: 0, conversations, ...more }) as unknown as State
  const shown = (s: State) => VIEWS.filter((view) => view.when(s)).map((view) => `${view.id} ${view.count(s)}`)
  expect(shown(state([c(0), c(4, { muted: true })]))).toEqual(['threads 0', 'activity 0', 'later 0'])
  expect(shown(state([c(3), c(1), c(2, { member: false })], { activity: 7, due: 1 }))).toEqual([
    'unreads 2',
    'threads 0',
    'activity 7',
    'later 1',
  ])
})
