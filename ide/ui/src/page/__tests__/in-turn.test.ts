import { afterEach, expect, it, vi } from 'vitest'
import { inTurn } from '../in-turn'

/** Reads that end when the test says so. */
function slowReads() {
  const ends: Array<{ resolve: (value: string) => void; reject: (error: Error) => void }> = []
  const ask = inTurn(() => new Promise<string>((resolve, reject) => ends.push({ resolve, reject })))
  return { ask, ends }
}
const settle = () => new Promise((resolve) => setTimeout(resolve, 0))

it('lets a read end that newer changes overtook, then reads once more for all of them', async () => {
  const { ask, ends } = slowReads()
  const first = ask()
  const later = [ask(), ask(), ask()]
  await settle()
  expect(ends).toHaveLength(1)
  ends[0].resolve('old')
  expect(await first).toBe('old')
  await settle()
  expect(ends).toHaveLength(2)
  ends[1].resolve('new')
  expect(await Promise.all(later)).toEqual(['new', 'new', 'new'])
  // Nobody asked since.
  await settle()
  expect(ends).toHaveLength(2)
})

it('starts at once when nothing is under way, and asks again during the second one', async () => {
  const { ask, ends } = slowReads()
  void ask()
  void ask()
  ends[0].resolve('one')
  await settle()
  const third = ask()
  await settle()
  expect(ends).toHaveLength(2)
  ends[1].resolve('two')
  await settle()
  ends[2].resolve('three')
  expect(await third).toBe('three')
  void ask()
  expect(ends).toHaveLength(4)
})

it('never runs two at once, also when somebody asks right as one ends', async () => {
  const { ask, ends } = slowReads()
  const first = ask().then(() => ask())
  const second = ask()
  ends[0].resolve('one')
  await settle()
  expect(ends).toHaveLength(2)
  ends[1].resolve('two')
  expect(await Promise.all([first, second])).toEqual(['two', 'two'])
})

afterEach(() => vi.useRealTimers())

it('goes on after an answer that never came', async () => {
  vi.useFakeTimers()
  const { ask, ends } = slowReads()
  const first = ask()
  const second = ask()
  const failed = expect(first).rejects.toThrow('no answer')
  await vi.advanceTimersByTimeAsync(60_000)
  await failed
  ends[1].resolve('fine')
  expect(await second).toBe('fine')
  expect(vi.getTimerCount()).toBe(0)
})

it('goes on after a read that failed', async () => {
  const { ask, ends } = slowReads()
  const first = ask()
  const second = ask()
  ends[0].reject(new Error('timed out'))
  await expect(first).rejects.toThrow('timed out')
  await settle()
  ends[1].resolve('fine')
  expect(await second).toBe('fine')
})

it('starts at once for a Refresh, and nobody waits for the lost answer any more', async () => {
  const { ask, ends } = slowReads()
  const lost = ask()
  const waiting = ask()
  const refreshed = ask({ now: true })
  expect(ends).toHaveLength(2)
  // Who asks from now on waits for that one.
  const later = ask()
  ends[1].resolve('fresh')
  expect(await refreshed).toBe('fresh')
  await settle()
  expect(ends).toHaveLength(3)
  ends[2].resolve('later')
  expect(await later).toBe('later')

  // The old answer comes after all: it takes nobody back, and who waited for
  // it is not forgotten.
  ends[0].resolve('old')
  expect(await lost).toBe('later')
  await settle()
  ends[3].resolve('newest')
  expect(await waiting).toBe('newest')
})
