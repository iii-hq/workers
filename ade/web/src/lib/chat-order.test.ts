import { afterEach, describe, expect, it } from 'vitest'
import { chatBeside, chatOrder, registerChatOrder } from './chat-order'

let ids = ['a', 'b', 'c']
const listed = (order: string[], open: string | null = null) =>
  registerChatOrder(() => ({ order, open }))
const first = () => registerChatOrder(() => ({ order: ids, open: null }))
let leave = first()
afterEach(() => {
  leave()
  ids = ['a', 'b', 'c']
  leave = first()
})

describe('the chat beside another one', () => {
  it('is the one below or above, and none at the end', () => {
    expect(chatBeside('a', 1)).toBe('b')
    expect(chatBeside('c', -1)).toBe('b')
    expect(chatBeside('c', 1)).toBeNull()
    expect(chatBeside('a', -1)).toBeNull()
    expect(chatBeside('elsewhere', 1, { wrap: true })).toBeNull()
  })

  it('goes on at the other end when it wraps, but never to itself', () => {
    expect(chatBeside('c', 1, { wrap: true })).toBe('a')
    expect(chatBeside('a', -1, { wrap: true })).toBe('c')
    ids = ['a']
    expect(chatBeside('a', 1, { wrap: true })).toBeNull()
  })

  it('passes over what leaves with it', () => {
    const skip = (id: string) => id === 'b'
    expect(chatBeside('a', 1, { skip })).toBe('c')
    expect(chatBeside('c', -1, { skip })).toBe('a')
    expect(chatBeside('c', 1, { skip: () => true, wrap: true })).toBeNull()
  })

  it('goes by the list as it is now, or by one that was read before', () => {
    const before = chatOrder()
    ids = ['b', 'c']
    expect(chatBeside('a', 1)).toBeNull()
    expect(chatBeside('a', 1, { order: before })).toBe('b')
  })
})

describe('the order', () => {
  it('is that of the list that came last, and of the other one after it', () => {
    const second = listed(['x'])
    expect(chatOrder()).toEqual(['x'])
    // One of two panes is closed, and the first list is still there.
    second()
    expect(chatOrder()).toEqual(['a', 'b', 'c'])
    const third = listed(['y'])
    leave()
    expect(chatOrder()).toEqual(['y'])
    third()
    expect(chatOrder()).toBeNull()
    expect(chatBeside('a', 1)).toBeNull()
  })

  it('is the one of the pane the chat is open in, however others are folded', () => {
    const left = listed(['a', 'b', 'c', 'd'], 'b')
    const right = listed(['a', 'b', 'z'], 'z')
    expect(chatBeside('b', 1)).toBe('c')
    expect(chatBeside('z', -1)).toBe('b')
    // Open nowhere: a list that has it.
    expect(chatBeside('d', -1)).toBe('c')
    expect(chatOrder()).toEqual(['a', 'b', 'z'])
    left()
    right()
  })
})
