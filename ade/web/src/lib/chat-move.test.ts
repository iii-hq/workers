import { afterEach, describe, expect, it, vi } from 'vitest'
import type { Conversation } from '@/types/chat'
import { CHAT_LIST_ARRANGEMENT_KEY } from './chat-list-arrangement'
import { chatForMove, orderWithoutList } from './chat-move'

const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  hydrated: true,
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})

const chats = [
  chat('a'),
  chat('b'),
  chat('c'),
  chat('b-1', { parentId: 'b' }),
  chat('b-1-1', { parentId: 'b-1' }),
]
const order = ['a', 'b', 'c']
const go = (step: 1 | -1, from: string | null, over = order) =>
  chatForMove({ step }, from, over, chats)

describe('chatForMove', () => {
  it('steps down and up the list, and goes round at both ends', () => {
    expect([go(1, 'a'), go(1, 'b'), go(1, 'c')]).toEqual(['b', 'c', 'a'])
    expect([go(-1, 'c'), go(-1, 'b'), go(-1, 'a')]).toEqual(['b', 'a', 'c'])
  })

  it('steps on from the main chat when a sub-agent of it is open', () => {
    expect(go(1, 'b-1-1')).toBe('c')
    expect(go(-1, 'b-1')).toBe('a')
  })

  it('goes to an end of the list from a chat that is not in it', () => {
    expect([go(1, 'gone'), go(-1, 'gone')]).toEqual(['a', 'c'])
    expect([go(1, null), go(-1, null)]).toEqual(['a', 'c'])
  })

  it('survives chats that name each other as parent', () => {
    const loop = [chat('x', { parentId: 'y' }), chat('y', { parentId: 'x' })]
    expect(chatForMove({ step: 1 }, 'x', order, loop)).toBe('a')
  })

  it('goes to a place in the list, and nowhere past its end', () => {
    expect(chatForMove({ index: 2 }, 'a', order, chats)).toBe('c')
    expect(chatForMove({ index: 3 }, 'a', order, chats)).toBeNull()
  })

  it('has nowhere to go in an empty list', () => {
    expect([go(1, 'a', []), go(-1, null, [])]).toEqual([null, null])
  })
})

describe('orderWithoutList', () => {
  const all = [
    chat('old', { updatedAt: 1 }),
    chat('new', { updatedAt: 3 }),
    chat('mid', { updatedAt: 2 }),
    chat('unsent', { updatedAt: 9, draft: true }),
    chat('sub', { updatedAt: 8, parentId: 'new' }),
    chat('side', { updatedAt: 7, sessionMetadata: { side_chat_of: 'old' } }),
  ]
  afterEach(() => vi.unstubAllGlobals())

  it('is the main chats, newest first', () => {
    expect(orderWithoutList(null, all)).toEqual(['new', 'mid', 'old'])
  })

  it('is the list as it was seen, without what is gone', () => {
    expect(orderWithoutList(['old', 'gone', 'new'], all)).toEqual([
      'old',
      'new',
    ])
  })

  it('leaves out what the reader archived in this browser', () => {
    const stored = { archivedChats: ['mid'] }
    vi.stubGlobal('window', {
      localStorage: {
        getItem: (key: string) =>
          key === CHAT_LIST_ARRANGEMENT_KEY ? JSON.stringify(stored) : null,
      },
    })
    expect(orderWithoutList(null, all)).toEqual(['new', 'old'])
    expect(orderWithoutList(['mid', 'old'], all)).toEqual(['old'])
  })
})
