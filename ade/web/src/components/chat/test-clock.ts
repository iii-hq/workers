import { vi } from 'vitest'

/** `performance.now` for tests that click buttons: they click in the instant
 *  one appears, and Send and Resume don't take a click that soon after Stop. */
export function testClock() {
  let ahead = 0
  const real = performance.now.bind(performance)
  vi.spyOn(performance, 'now').mockImplementation(() => real() + ahead)
  return {
    later(ms: number) {
      ahead += ms
    },
  }
}
