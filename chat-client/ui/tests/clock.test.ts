import { expect, it } from 'vitest'
import { twelveHours } from '../src/clock'

it('reads the hours as the person chose, else as the browser does', () => {
  expect(twelveHours('12h', false)).toBe(true)
  expect(twelveHours('24h', true)).toBe(false)
  for (const none of ['system', undefined]) {
    expect(twelveHours(none, true)).toBe(true)
    expect(twelveHours(none, false)).toBe(false)
    expect(twelveHours(none, undefined)).toBe(false)
  }
})
