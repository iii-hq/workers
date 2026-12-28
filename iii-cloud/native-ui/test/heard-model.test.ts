/** What a chart says to who hears it: what it is and what it shows, in one sentence. */
import { describe, expect, it } from 'vitest'
import type { Bars } from '../src/model/api'
import {
  failedHeard,
  memoryHeard,
  problemsHeard,
  quickHeard,
  requestsHeard,
  servedHeard,
  tookHeard,
  whenHeard,
} from '../src/model/heard'
import { HOUR, MINUTE, NOW } from './world'

const bars = (requests: number[], errors: number[], asOf: number | null = NOW): Bars => ({
  from: NOW - requests.length * 15 * MINUTE,
  every: 15 * MINUTE,
  requests,
  errors,
  timed: null,
  quick: null,
  asOf,
})
const GIB = 1024 ** 3

describe('a chart', () => {
  it('of requests says whose, how many and how many failed', () => {
    const what = 'courier production, the last three hours'
    expect(requestsHeard(what, bars([5000, 812], [0, 60]))).toBe(`${what}: 5,812 requests, 60 failed`)
    expect(failedHeard(what, bars([5000, 812], [0, 60]))).toBe(`The 60 that failed. ${what}`)
    expect(requestsHeard(what, bars([1], [0]))).toBe(`${what}: 1 request`)
    // None and not counted are two things.
    expect(requestsHeard(what, bars([0], [0]))).toBe(`${what}: 0 requests`)
    expect(requestsHeard(what, bars([0], [0], null))).toBe(`${what}: its requests aren’t counted`)
  })
  it('of memory says the most it took, of what its machine has', () => {
    const title = 'Memory of tracker, of 1 GiB'
    expect(memoryHeard(title, [GIB / 2, null, GIB * 0.99], GIB, 6)).toBe(
      `${title}: at most 99% of it, restarted 6 times`,
    )
    expect(memoryHeard('Memory of tracker', [GIB / 2], null, 0)).toBe('Memory of tracker: at most 512 MiB')
    expect(memoryHeard(title, [null], GIB, 0)).toBe(`${title}: not read`)
  })
  it('of versions says the longest, and what is usual', () => {
    expect(tookHeard([6 * MINUTE, 4 * MINUTE, null], 4 * MINUTE, 1)).toBe(
      'How long the 3 versions here took to go live: 6 minutes at most, usually 4 minutes, 1 failed',
    )
    expect(tookHeard([null], null, 0)).toBe('How long the version here took to go live: not known')
    expect(
      servedHeard([
        { number: 57, ms: HOUR },
        { number: 56, ms: 20 * HOUR },
        { number: 55, ms: null },
      ]),
    ).toBe('How long each version served: #56 the longest, 20 hours')
  })
  it('of the log and of how fast says its numbers', () => {
    expect(problemsHeard({ warn: [0, 12], error: [549, 0] })).toBe(
      'Warnings and errors in the log: 12 warnings and 549 errors',
    )
    expect(problemsHeard({ warn: [0], error: [0] })).toBe('Warnings and errors in the log: none')
    expect(problemsHeard(null)).toBe('Warnings and errors in the log: not read')
    expect(quickHeard([40, null, 92])).toBe('The share of requests answered within 0.3 seconds: from 40% to 92%')
    expect(quickHeard([55, 55])).toMatch(/: 55%$/)
  })
})

describe('some words and their moment', () => {
  it('are one sentence with how long ago it was, and never the whole date', () => {
    expect(whenHeard('since', 16 * MINUTE)).toBe('since 16 minutes ago')
    expect(whenHeard('Given at', 16 * MINUTE)).toBe('Given, 16 minutes ago')
    expect(whenHeard('It was there again on', 48 * HOUR)).toBe('It was there again, 2 days ago')
    expect(whenHeard('Leo,', 20 * HOUR)).toBe('Leo, 20 hours ago')
    expect(whenHeard('Newest, from', 2 * HOUR)).toBe('Newest, 2 hours ago')
    expect(whenHeard('In production since', 2 * HOUR)).toBe('In production since 2 hours ago')
    expect(whenHeard('', 2 * HOUR)).toBe('2 hours ago')
  })
  it('say in how long what is to come is, and never that it was', () => {
    expect(whenHeard('Looked at again at', -4 * HOUR)).toBe('Looked at again, in 4 hours')
    expect(whenHeard('Looked at again on', -48 * HOUR)).toBe('Looked at again, in 2 days')
    // This device's clock may be some seconds behind iii cloud's.
    expect(whenHeard('Given at', -5000)).toBe('Given, 0 seconds ago')
  })
  it('say how long is left of what is still good', () => {
    expect(whenHeard('good until', -10 * MINUTE)).toBe('good for 10 minutes')
    expect(whenHeard('good until', MINUTE)).toBe('good until')
  })
})
