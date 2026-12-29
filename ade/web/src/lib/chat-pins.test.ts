import { describe, expect, it } from 'vitest'
import { type ChatPin, inPinOrder, pinAt, pinIn } from './chat-pins'

const pins: [string, ChatPin][] = [
  ['c', { at: 1, position: 5 }],
  ['a', { at: 3, position: -2 }],
  ['b', { at: 2, position: 0 }],
]
/** Where `id` stands once it has the pin it would get at `place`. */
const placed = (id: string, place: { above?: string; below?: string }) =>
  inPinOrder([
    ...pins.filter(([other]) => other !== id),
    [id, pinAt(id, place, pins, 9)],
  ])
    .map(([other]) => other)
    .join('')

describe('pins', () => {
  it('reads only what the engine writes as one', () => {
    expect(pinIn({ pinned: { at: 1, position: -0.5 } })).toEqual({
      at: 1,
      position: -0.5,
    })
    for (const pinned of [undefined, null, true, 5, { at: 1 }])
      expect(pinIn({ pinned })).toBeUndefined()
    expect(pinIn(undefined)).toBeUndefined()
  })

  it('orders two on one place as the engine does', () => {
    const tie = (at: number): ChatPin => ({ at, position: 1 })
    expect(
      inPinOrder([
        ['b', tie(1)],
        ['a', tie(1)],
        ['late', tie(2)],
      ]).map(([id]) => id),
    ).toEqual(['late', 'a', 'b'])
  })

  it('shows a pin on top, or beside the one that was named', () => {
    expect(placed('new', {})).toBe('newabc')
    expect(placed('new', { above: 'b' })).toBe('anewbc')
    expect(placed('new', { below: 'c' })).toBe('abcnew')
    expect(placed('a', { below: 'b' })).toBe('bac')
    expect(placed('c', { above: 'a' })).toBe('cab')
  })

  it('leaves a pinned one where it is when the neighbour is gone', () => {
    expect(pinAt('b', { below: 'gone' }, pins, 9)).toEqual(pins[2][1])
    expect(placed('new', { below: 'gone' })).toBe('newabc')
    expect(pinAt('new', {}, [], 9)).toEqual({ at: 9, position: 0 })
  })
})
