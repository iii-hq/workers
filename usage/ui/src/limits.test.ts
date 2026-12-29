import { describe, expect, it } from 'vitest'
import { evenUse, familiesOf, levelOf, noteOf, resets, usedNow, withReadings } from './limits'

const HOUR = 3_600_000
const now = new Date(2026, 11, 29, 12, 0).getTime()
const ADDRESS = 'ana.beispiel@example.com'

const usage = (five: number, week: number, more: object = {}) => ({
  as_of_ms: now,
  plan: 'pro',
  windows: [
    { kind: 'five_hour', used_percent: five, resets_at_ms: now + 2 * HOUR },
    { kind: 'week', model: 'Opus', used_percent: week, resets_at_ms: now + 84 * HOUR },
  ],
  ...more,
})
const answer = (...accounts: object[]) => ({
  harnesses: [
    { id: 'codex', name: 'Codex', accounts },
    { id: 'none', name: 'None', accounts: [] },
  ],
})

describe('what the page keeps of an account', () => {
  it('has no address and no plan in it, wherever the answer has one', () => {
    const kept = familiesOf(
      answer(
        { id: 'a', name: 'Work', email: ADDRESS, plan: 'max', organization: `${ADDRESS}'s Organization`, usage: usage(1, 2) },
        { id: 'b', name: ADDRESS, email: ADDRESS, usage: usage(3, 4, { error: { code: 'x', message: `${ADDRESS} is out` } }) },
        { id: 'c', name: `Private (${ADDRESS})`, folder: `~/${ADDRESS}`, usage: null },
        { id: 'd', usage: null },
      ),
    )
    expect(kept).toHaveLength(1)
    expect(kept[0].accounts.map(({ name }) => name)).toEqual(['Codex · Work', 'Codex · 2', 'Codex · 3', 'Codex · 4'])
    const again = withReadings(kept, answer({ id: 'a', email: ADDRESS, usage: usage(9, 9) }))
    for (const state of [kept, again]) {
      const text = JSON.stringify(state)
      expect(text).not.toContain('example.com')
      expect(text).not.toMatch(/max|pro/i)
    }
  })

  it('writes a name as text with an end', () => {
    const [{ accounts }] = familiesOf(answer({ id: 'a', name: `W\u202eork${'x'.repeat(200)}`, usage: null }))
    expect(accounts[0].name).toContain('\\u{202e}')
    expect(accounts[0].name.length).toBeLessThan(100)
  })
})

describe('the figures', () => {
  const [family] = familiesOf(answer({ id: 'a', name: 'Work', usage: usage(83.4, 100) }))
  const [five, week] = family.accounts[0].reading?.windows ?? []

  it('say how much is used, how far the time is and when it is back', () => {
    expect([five.label, week.label]).toEqual(['5 hours', 'This week · Opus'])
    expect([usedNow(five, now), usedNow(week, now)]).toEqual([83, 100])
    expect([levelOf(79), levelOf(83), levelOf(100)]).toEqual(['normal', 'high', 'full'])
    expect([evenUse(five, now), evenUse(week, now)]).toEqual([60, 50])
    expect(resets(five, now)).toMatch(/^Resets (14:00|2:00\sPM)$/i)
    expect(resets(week, now)).toMatch(/^Resets Sat /)
  })

  it('are unknown once a reset has passed, and never 0 %', () => {
    const later = now + 3 * HOUR
    expect(usedNow(five, later)).toBeNull()
    expect(evenUse(five, later)).toBeNull()
    expect(resets(five, later)).toBe('Reset since the last reading')
  })

  it('say how old they are and why there are none', () => {
    const [account] = family.accounts
    expect(noteOf(account, now)).toBeNull()
    expect(noteOf(account, now + 5 * 60_000)).toBe('Read 5 minutes ago.')
    const [missed] = withReadings([family], answer())[0].accounts
    expect(noteOf(missed, now)).toBe('Couldn’t be read just now.')
    expect(noteOf(missed, now + 3 * HOUR)).toBe('Couldn’t be read just now; these are from 3 hours ago.')
    expect(noteOf({ ...account, reading: null }, now)).toBe('Unknown: nobody has read its limits yet.')
    expect(noteOf({ ...account, reading: null, signedOut: true }, now)).toBe('Not signed in.')
    // Never read before, and the first reading doesn't come either.
    const [unread] = withReadings([{ ...family, accounts: [{ ...account, reading: null }] }], answer())[0].accounts
    expect(noteOf(unread, now)).toBe('Couldn’t be read just now.')
  })
})
