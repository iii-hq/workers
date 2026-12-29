import { afterEach, describe, expect, it } from 'vitest'
import { forgetHostTimeForTests, hostNow, noteHostTime } from './host-clock'

const NOW = 1_800_000_000_000
const MINUTE = 60_000

afterEach(forgetHostTimeForTests)

describe('the host’s clock', () => {
  it('is this device’s until the host has said its time', () => {
    expect(hostNow(NOW)).toBe(NOW)
    for (const none of [undefined, 1, Number.NaN, 'yesterday'])
      noteHostTime(none, NOW)
    expect(hostNow(NOW)).toBe(NOW)
  })

  it.each([3 * MINUTE, -3 * MINUTE])(
    'follows a host that is %i ms ahead',
    (ahead) => {
      noteHostTime(NOW + ahead, NOW)
      expect(hostNow(NOW + 5_000)).toBe(NOW + 5_000 + ahead)
    },
  )

  it('leaves out what is only the way here', () => {
    noteHostTime(NOW - 120, NOW)
    expect(hostNow(NOW)).toBe(NOW)
  })

  it('goes by the event that came quickest', () => {
    noteHostTime(NOW + MINUTE - 40, NOW)
    // Held back for 8 s on a bad line.
    noteHostTime(NOW + MINUTE, NOW + 8_000)
    expect(hostNow(NOW)).toBe(NOW + MINUTE - 40)
  })

  it('stays right when many old events are sent again', () => {
    noteHostTime(NOW - 30, NOW)
    for (let n = 0; n < 200; n++) noteHostTime(NOW - 3_600_000 + n, NOW + n)
    expect(hostNow(NOW + 200)).toBe(NOW + 200)
  })

  it('follows a device whose clock is set right', () => {
    noteHostTime(NOW + 4 * MINUTE, NOW)
    // Set right, and later than the first one counts.
    noteHostTime(NOW + 9 * MINUTE, NOW + 9 * MINUTE)
    expect(hostNow(NOW + 9 * MINUTE)).toBe(NOW + 9 * MINUTE)
  })
})
