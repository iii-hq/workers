import { describe, expect, it } from 'vitest'
import { Acting } from './acting'

describe('a row the person is acting on', () => {
  it('says it once, whether the list drops it before or after', () => {
    const before = new Acting()
    before.started('a', 2)
    expect(before.gone('a')).toBe(true)
    before.said('a')
    const after = new Acting()
    after.started('a', 2)
    after.said('a')
    expect(after.gone('a')).toBe(true)
    // It came back (the deploy was refused later) and closed somewhere else: that is news again.
    expect([before.gone('a'), after.gone('a')]).toEqual([false, false])
  })
  it('refused because it closed elsewhere meanwhile: that is still to be said, in its place', () => {
    const acting = new Acting()
    acting.started('a', 2)
    acting.gone('a')
    expect(acting.refused('a')).toBe(2)
    acting.started('b', 0)
    expect(acting.refused('b')).toBeNull()
    expect(acting.gone('b')).toBe(false)
  })
  it("isn't concerned with the others", () => {
    expect(new Acting().gone('a')).toBe(false)
  })
})
