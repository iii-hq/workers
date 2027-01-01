import { describe, expect, it } from 'vitest'
import { isLimited, statusFailureOf } from './status-failure'

describe('statusFailureOf', () => {
  it('reads the code, and the reset when there is one', () => {
    expect(
      statusFailureOf({ code: 'llm.usage_limit', resets_at_ms: 7 }),
    ).toEqual({ code: 'llm.usage_limit', resetsAtMs: 7 })
    expect(statusFailureOf({ code: 'llm.auth_expired' })).toEqual({
      code: 'llm.auth_expired',
    })
  })

  it('drops a reset no clock can show, such as one in nanoseconds', () => {
    const { code } = { code: 'llm.usage_limit' }
    expect(statusFailureOf({ code, resets_at_ms: 1.7e18 })).toEqual({ code })
    expect(statusFailureOf({ code, resets_at_ms: 8.64e15 })?.resetsAtMs).toBe(
      8.64e15,
    )
  })

  it('has none from an engine without the field, or without a code', () => {
    expect(statusFailureOf(undefined)).toBeUndefined()
    expect(statusFailureOf({ code: '' })).toBeUndefined()
    expect(statusFailureOf({} as never)).toBeUndefined()
  })
})

describe('isLimited', () => {
  const statusFailure = { code: 'llm.usage_limit' }

  it('is a chat that failed on its usage limit, and no other', () => {
    expect(isLimited({ status: 'error', statusFailure })).toBe(true)
    expect(isLimited({ status: 'error' })).toBe(false)
    expect(
      isLimited({ status: 'error', statusFailure: { code: 'llm.transient' } }),
    ).toBe(false)
    // A send marks the chat working before the engine says so.
    expect(isLimited({ status: 'working', statusFailure })).toBe(false)
  })
})
