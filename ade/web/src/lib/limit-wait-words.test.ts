import { describe, expect, it } from 'vitest'
import type { TimeStyle } from '@/lib/claude-accounts-words'
import {
  limitWaitRowWords,
  limitWaitWords,
  nextWordsChange,
} from './limit-wait-words'
import { type LimitWait, parseLimitWait } from './limit-waits'

const at = (iso: string) => Date.parse(`2026-12-${iso}:00Z`)
/** Friday, 19:00. */
const now = at('25T19:00')
const style: TimeStyle = { now, timeZone: 'UTC', locale: 'en-US', hour24: true }

function wait(patch: Partial<LimitWait>): LimitWait {
  return {
    sessionId: 's1',
    reason: 'limit',
    turnId: 't1',
    state: 'waiting',
    resetsAtMs: null,
    dueAtMs: null,
    ownTry: false,
    trying: false,
    lastTriedAtMs: null,
    canCarryOn: true,
    ...patch,
  }
}

const says = (patch: Partial<LimitWait>) => {
  const words = limitWaitWords(wait(patch), style)
  return words && [words.line, ...words.actions.map(({ label }) => label)]
}

describe('limitWaitWords', () => {
  const tonight = at('25T23:00')
  it('says until when a chat waits, with the day when it is another one', () => {
    const until = (dueAtMs: number) => says({ dueAtMs, resetsAtMs: dueAtMs })
    const buttons = ["Don't wait", 'Try now']
    expect(until(tonight)).toEqual([
      'Usage limit reached. Carries on at 23:00',
      ...buttons,
    ])
    expect(until(at('26T09:00'))?.[0]).toBe(
      'Usage limit reached. Carries on tomorrow 09:00',
    )
    expect(until(at('28T09:00'))?.[0]).toBe(
      'Usage limit reached. Carries on Mon 09:00',
    )
    expect(says({ dueAtMs: at('25T19:07'), ownTry: true })).toEqual([
      'Usage limit reached. Tries again at 19:07',
      ...buttons,
    ])
    // Its time has come and something holds it: an open card, no connection.
    expect(until(now)?.[0]).toBe(
      'Usage limit reached. Carries on as soon as it can',
    )
  })

  // Prevents: a schedule's chat that says it failed, or that it is at a limit, while
  // the harness is about to run it again.
  it('says why a chat waits for its provider, and when it tries again', () => {
    const away = { reason: 'provider_away', dueAtMs: tonight } as const
    const buttons = ["Don't wait", 'Try now']
    expect(says(away)).toEqual([
      'No answer came through. Tries again at 23:00',
      ...buttons,
    ])
    expect(says({ ...away, dueAtMs: now })?.[0]).toBe(
      'No answer came through. Tries again as soon as it can',
    )
    const signIn = { ...away, reason: 'signed_out' } as const
    expect(says(signIn)).toEqual([
      'A new sign-in is needed. Tries again at 23:00',
      ...buttons,
    ])
    const waits = (patch: Partial<LimitWait>) =>
      limitWaitWords(wait(patch), style)?.waits
    // That one is the person's to do.
    expect([waits(away), waits(signIn)]).toEqual([true, false])
    // Ended, or a try runs.
    expect(says({ ...away, state: 'off', dueAtMs: null })).toBeNull()
    expect(says({ ...away, trying: true })).toBeNull()
  })

  it('offers to carry on only while there is a time to wait for', () => {
    expect(says({ state: 'off', resetsAtMs: tonight })).toEqual([
      'Usage limit reached. Back at 23:00',
      'Carry on at 23:00',
      'Try now',
    ])
    expect(says({ state: 'off', resetsAtMs: now - 1 })).toEqual([
      'The limit is back',
      'Try now',
    ])
    expect(says({ state: 'off' })).toEqual(['Usage limit reached', 'Try now'])
  })

  it('offers no button that could not keep its promise', () => {
    const never = { state: 'off', canCarryOn: false } as const
    expect(says({ ...never, resetsAtMs: tonight })).toEqual([
      'Usage limit reached. Back at 23:00',
    ])
    expect(says(never)).toEqual(['Usage limit reached'])
  })

  it('says why it no longer starts by itself', () => {
    const lastTriedAtMs = at('25T18:22')
    expect(says({ state: 'gave_up', lastTriedAtMs })).toEqual([
      'The limit still holds. Last tried at 18:22',
      'Try now',
    ])
    expect(says({ state: 'late', resetsAtMs: at('24T09:00') })).toEqual([
      'The limit is back since Thu 09:00',
      'Try now',
    ])
    // The time it was given last has come: that is what counts now.
    const back = says({ state: 'gave_up', lastTriedAtMs, resetsAtMs: now - 1 })
    expect(back?.[0]).toBe('The limit is back')
    // Longer ago than a week: the weekday alone would be another one.
    expect(says({ state: 'late', resetsAtMs: at('10T09:00') })?.[0]).toBe(
      'The limit is back since Dec 10 09:00',
    )
  })

  it('says nothing while an answer runs that tries it', () => {
    expect(says({ dueAtMs: tonight, trying: true })).toBeNull()
  })

  it('counts only a waiting chat as one that needs nobody', () => {
    const waits = (patch: Partial<LimitWait>) =>
      limitWaitWords(wait(patch), style)?.waits
    expect(waits({ dueAtMs: tonight })).toBe(true)
    for (const state of ['off', 'gave_up', 'late'] as const)
      expect(waits({ state })).toBe(false)
  })
})

describe('limitWaitRowWords', () => {
  it('is short beside the name and whole for whoever hears it', () => {
    const row = (untilMs: number) => limitWaitRowWords(untilMs, style)
    expect(row(at('25T23:00'))).toEqual({
      short: 'Waits until 23:00',
      long: 'Usage limit reached. Carries on at 23:00',
    })
    expect(row(at('26T09:00'))).toEqual({
      short: 'Waits until tomorrow 09:00',
      long: 'Usage limit reached. Carries on tomorrow 09:00',
    })
    expect(row(now)).toEqual({
      short: 'Waits to carry on',
      long: 'Usage limit reached. Carries on as soon as it can',
    })
    const away = (untilMs: number) =>
      limitWaitRowWords(untilMs, style, 'provider_away')
    expect(away(at('25T23:00'))).toEqual({
      short: 'Waits until 23:00',
      long: 'No answer came through. Tries again at 23:00',
    })
    expect(away(now).long).toBe(
      'No answer came through. Tries again as soon as it can',
    )
  })
})

describe('nextWordsChange', () => {
  it('is the next time of the record, or the quarter hour midnight lies on', () => {
    const soon = now + 60_000
    expect(nextWordsChange(wait({ dueAtMs: soon }), now)).toBe(soon)
    expect(nextWordsChange(wait({ dueAtMs: now }), now)).toBe(at('25T19:15'))
    expect(nextWordsChange(wait({}), at('25T23:50'))).toBe(at('26T00:00'))
  })
})

describe('parseLimitWait', () => {
  it('reads the harness record, and nothing it does not know', () => {
    const raw = {
      session_id: 's1',
      turn_id: 't1',
      state: 'waiting',
      by: 'setting',
      since_ms: 1,
      due_at_ms: 5,
      step: 0,
      can_carry_on: true,
    }
    expect(parseLimitWait(raw)).toEqual(wait({ dueAtMs: 5, ownTry: true }))
    expect(parseLimitWait({ ...raw, trying: 'harness' })?.trying).toBe(true)
    for (const other of [null, 'x', { ...raw, state: 'new' }, { state: 'off' }])
      expect(parseLimitWait(other)).toBeNull()
  })
})
