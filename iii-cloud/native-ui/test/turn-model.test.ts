/** What is long is read in parts: one for each step the host gives, however many ask at once. */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { turn } from '../src/model/turn'

beforeEach(() => {
  vi.useFakeTimers()
})
afterEach(() => {
  vi.useRealTimers()
})

/** What the host does after each step: whatever waits on a promise, and no timer. */
const settled = async () => {
  for (let i = 0; i < 20; i++) await Promise.resolve()
}

describe('a turn', () => {
  it('is one for each step, in the order they were asked for', async () => {
    const had: string[] = []
    for (const who of ['one page', 'the other', 'what is drawn']) void turn().then(() => had.push(who))
    const steps: string[] = []
    await settled()
    for (let i = 0; i < 3; i++) {
      vi.runOnlyPendingTimers()
      await settled()
      steps.push(had.join(', '))
    }
    expect(steps).toEqual(['one page', 'one page, the other', 'one page, the other, what is drawn'])
  })
})
