import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createPageClock } from './page-clock'

beforeEach(() => void vi.useFakeTimers())
afterEach(() => void vi.useRealTimers())

it('counts the time in which the page runs, and a stall as one tick', () => {
  const clock = createPageClock()
  clock.run(1000)
  vi.advanceTimersByTime(300)
  expect(clock.now()).toBe(300)
  // Stuck: the time goes on, and no timer fires.
  vi.setSystemTime(Date.now() + 5000)
  expect(clock.now()).toBe(400)
  vi.advanceTimersByTime(100)
  expect(clock.now()).toBe(400)
  vi.advanceTimersByTime(200)
  expect(clock.now()).toBe(600)
})

it('stands still when nobody waits for it, and goes on from there', () => {
  const clock = createPageClock()
  clock.run(200)
  vi.advanceTimersByTime(60_000)
  expect(vi.getTimerCount()).toBe(0)
  const stood = clock.now()
  clock.run(100)
  expect(clock.now()).toBe(stood)
  clock.stop()
  expect(vi.getTimerCount()).toBe(0)
})
