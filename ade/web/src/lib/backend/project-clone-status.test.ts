import { expect, it } from 'vitest'
import { newerClone, parseProjectClone } from './project-clone-status'

const clone = (state: string, started_at: number, revision: number) =>
  parseProjectClone({ id: 'c1', state, started_at, revision })

it.each([
  ['goes on', ['running', 1, 5], ['running', 1, 6]],
  // After a crash the worker counts on from what it had kept.
  ['was interrupted', ['running', 1, 500], ['interrupted', 1, 4]],
  ['is tried again', ['interrupted', 1, 4], ['waiting', 2, 3]],
])('a clone %s, whichever is told first', (_what, before, after) => {
  const old = clone(...(before as [string, number, number]))
  const now = clone(...(after as [string, number, number]))
  expect(newerClone(old, now)).toBe(now)
  expect(newerClone(now, old)).toBe(now)
})

it('takes what the harness says itself', () => {
  const running = clone('running', 1, 500)
  // Its start is another one than the worker's.
  const unknown = clone('unknown', 9, 0)
  const lost = clone('interrupted', 0, 0)
  expect(newerClone(running, unknown)).toBe(unknown)
  expect(newerClone(running, lost)).toBe(lost)
  expect(newerClone(unknown, running)).toBe(running)
})

it('has none any more once it is done', () => {
  expect(
    newerClone(clone('running', 1, 5), clone('done', 1, 6)),
  ).toBeUndefined()
})
