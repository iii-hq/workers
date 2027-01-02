// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { buildLockedSendRequest } from '@/lib/backend/real'
import { setTimeZoneTold, timeZoneOption } from './time-zone'

function browserIn(timeZone: string | undefined) {
  vi.spyOn(Intl.DateTimeFormat.prototype, 'resolvedOptions').mockReturnValue({
    timeZone,
  } as Intl.ResolvedDateTimeFormatOptions)
}

afterEach(() => {
  vi.restoreAllMocks()
  localStorage.clear()
})

describe('the time zone a message carries', () => {
  it("is this browser's", () => {
    browserIn('America/New_York')
    expect(timeZoneOption()).toEqual({ time_zone: 'America/New_York' })
    expect(buildLockedSendRequest('hi', 's1', 'm1').options).toMatchObject({
      time_zone: 'America/New_York',
    })
  })

  it('is left out when the browser knows none', () => {
    browserIn(undefined)
    expect(timeZoneOption()).toEqual({})
  })

  it('is UTC once turned off, so the chat forgets the zone it had', () => {
    browserIn('America/New_York')
    setTimeZoneTold(false)
    expect(timeZoneOption()).toEqual({ time_zone: 'UTC' })
    setTimeZoneTold(true)
    expect(timeZoneOption()).toEqual({ time_zone: 'America/New_York' })
  })

  it('stays turned off in this tab when the browser stores nothing', () => {
    browserIn('America/New_York')
    const refuse = () => {
      throw new DOMException('no storage', 'SecurityError')
    }
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(refuse)
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(refuse)
    expect(timeZoneOption()).toEqual({ time_zone: 'America/New_York' })
    setTimeZoneTold(false)
    expect(timeZoneOption()).toEqual({ time_zone: 'UTC' })
  })
})
