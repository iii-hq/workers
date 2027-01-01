import { describe, expect, it } from 'vitest'
import type { TimeStyle } from '@/lib/claude-accounts-words'
import {
  limitWaitRowWords,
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
