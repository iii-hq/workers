import { expect, it } from 'vitest'
import { archiveHolds } from '@/lib/archive-hold'
import { AWAITING_ANSWER_REASON } from '@/lib/chat-activity'
import type { Conversation } from '@/types/chat'

const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})
const under = (parentId: string, extra: Partial<Conversation> = {}) =>
  chat(`under ${parentId}`, { parentId, ...extra })
/** What holds the chat called `main`. */
const hold = (...conversations: Conversation[]) =>
  archiveHolds(conversations).get('main')

it('is held by work, its own or that of anything below it', () => {
  expect(hold(chat('main', { status: 'working' }))).toBe('work')
  expect(hold(chat('main'), under('main', { status: 'done' }))).toBeUndefined()
  expect(
    hold(
      under('under main', { status: 'working' }),
      under('main'),
      chat('main'),
    ),
  ).toBe('work')
  const side = { sessionMetadata: { side_chat_of: 'main' } }
  expect(hold(chat('main'), chat('side', { ...side, status: 'working' }))).toBe(
    'work',
  )
})

it('asks when it waits for the person, unless something still works', () => {
  const asking = { status: 'working', needsYou: 'approval' } as const
  expect(hold(chat('main', asking))).toBe('asks')
  const question = { status: 'done', statusReason: AWAITING_ANSWER_REASON }
  expect(hold(chat('main', question as Partial<Conversation>))).toBe('asks')
  expect(hold(chat('main'), under('main', asking))).toBe('asks')
  const working = chat('other', { parentId: 'main', status: 'working' })
  expect(hold(chat('main'), under('main', asking), working)).toBe('work')
  expect(hold(chat('main'), working, under('main', asking))).toBe('work')
})

it('is at work while it goes on with its question open', () => {
  const open = { status: 'working', needsYou: 'question' } as const
  expect(hold(chat('main', open))).toBe('work')
  const pending = { ...open, statusReason: 'waiting for pending calls' }
  expect(hold(chat('main', pending as Partial<Conversation>))).toBe('asks')
})

it('does not wait for an observer, or for a failure', () => {
  const waitingOn = { observers: 1, labels: [] }
  expect(hold(chat('main', { status: 'done', waitingOn }))).toBeUndefined()
  expect(hold(chat('main', { status: 'error' }))).toBeUndefined()
})

it('ends where two chats name each other', () => {
  const a = chat('main', { parentId: 'b', status: 'working' })
  expect(hold(a, chat('b', { parentId: 'main' }))).toBe('work')
})

it('asks before archiving a chat that needs the person elsewhere', () => {
  const action = { status: 'working', needsYou: 'action' } as const
  expect(hold(chat('main', action))).toBe('asks')
  expect(hold(chat('main'), under('main', action))).toBe('asks')
})
