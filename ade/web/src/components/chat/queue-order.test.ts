import { describe, expect, it } from 'vitest'
import { arrangedAround, movedBefore } from './queue-order'

describe('the order of the queue while a message is moved', () => {
  it('puts it beside the one it passed', () => {
    expect(arrangedAround(['a', 'b', 'c'], 'c', { before: 'a' })).toEqual([
      'c',
      'a',
      'b',
    ])
    expect(arrangedAround(['a', 'b', 'c'], 'a', { after: 'c' })).toEqual([
      'b',
      'c',
      'a',
    ])
  })

  it('names the message it now stands before, or the end', () => {
    const was = ['a', 'b', 'c']
    expect(movedBefore(was, ['c', 'a', 'b'], 'c')).toBe('a')
    expect(movedBefore(was, ['b', 'c', 'a'], 'a')).toBeNull()
  })

  // Prevents: a grip picked up and put back asking the harness for a move.
  it('is no move when it ends where it started', () => {
    expect(movedBefore(['a', 'b'], ['a', 'b'], 'a')).toBeUndefined()
    expect(movedBefore(['a', 'b'], ['a', 'b'], 'b')).toBeUndefined()
  })
})
