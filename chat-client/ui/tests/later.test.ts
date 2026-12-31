import { expect, it } from 'vitest'
import type { Scheduled } from '../src/api'
import { goesOut, waitsIn } from '../src/later'

const one = (id: string, at: number, words: string, more: Partial<Scheduled> = {}) =>
  ({ id, at, words, problem: null, place: { conversation: 'c', thread: null }, ...more }) as Scheduled

it('says what goes out, the first one first, and nothing of what could not', () => {
  const all = [
    one('b', 2, 'on Monday at 9:00'),
    one('a', 1, 'tomorrow at 9:00'),
    one('late', 0, 'yesterday at 9:00', { problem: 'Not sent: no machine of yours was on yesterday at 9:00.' }),
    one('t', 3, 'today at 15:00', { place: { conversation: 'c', thread: 't' } as Scheduled['place'] }),
    one('gone', 4, 'today at 15:00', { place: null }),
  ]
  expect(goesOut(waitsIn(all, 'c'))).toBe('2 messages go out, the first tomorrow at 9:00')
  expect(goesOut(waitsIn(all, 'c', 't'))).toBe('1 message goes out today at 15:00')
  expect(waitsIn(all, 'd')).toEqual([])
})
