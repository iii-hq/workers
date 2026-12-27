import { afterEach, describe, expect, it } from 'vitest'
import { chatBeside, chatOrder, registerChatOrder } from './chat-order'

let ids = ['a', 'b', 'c']
let leave = registerChatOrder(() => ids)
afterEach(() => {
  leave()
  ids = ['a', 'b', 'c']
  leave = registerChatOrder(() => ids)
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
    const second = registerChatOrder(() => ['x'])
    expect(chatOrder()).toEqual(['x'])
    // One of two panes is closed, and the first list is still there.
    second()
    expect(chatOrder()).toEqual(['a', 'b', 'c'])
    const third = registerChatOrder(() => ['y'])
    leave()
    expect(chatOrder()).toEqual(['y'])
    third()
    expect(chatOrder()).toBeNull()
    expect(chatBeside('a', 1)).toBeNull()
  })
})
