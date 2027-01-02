import { expect, test } from 'vitest'
import { fromCursor } from '../src/errors.ts'
import { Place } from './support.ts'

const ended = async (fields: string) => {
  const place = new Place(`
    export const turn = ({ errors }) => { throw new errors.RateLimitError('Usage limit exceeded', ${fields}) }`)
  const running = place.start()
  const { error } = await running.prompt(await running.ready())
  expect(place.calls('send')).toHaveLength(1)
  expect(error).toMatchObject({ code: -32603, message: 'Usage limit exceeded' })
  return error.data
}

test('a limit without a time names none', async () => {
  expect(await ended('{}')).toEqual({ usage_limit: true })
  expect(await ended('{ isRetryable: true, rateLimit: { limit: 5 } }')).toEqual({ usage_limit: true })
  expect(await ended("{ isRetryable: false, retryAfterMs: 'soon' }")).toEqual({ usage_limit: true })
})

test('a limit with a time says when it is over', async () => {
  const reset = '{ isRetryable: false, rateLimit: { reset: 1798400000 } }'
  expect(await ended(reset)).toEqual({ usage_limit: true, resets_at_ms: 1_798_400_000_000 })
  const before = Date.now() + 60_000
  const { resets_at_ms } = await ended('{ isRetryable: true, retryAfterMs: 60000, rateLimit: { reset: 1 } }')
  expect(resets_at_ms).toBeGreaterThanOrEqual(before)
  expect(resets_at_ms).toBeLessThanOrEqual(Date.now() + 60_000)
})

// Sentences from T3 Code's Cursor tests, Copyright (c) 2026 T3 Tools Inc. MIT License, see README.md.
test.each([
  ['PRO_USER_USAGE_LIMIT', 'No more requests', true],
  ['RATE_LIMITED_CHANGEABLE', "You've hit your usage limit", true],
  ['RATE_LIMITED', "Increase limits for faster responses You're out of usage.", true],
  ['USAGE_PRICING_REQUIRED', 'Weekly usage limit reached. It resets in 5 days.', true],
  ['USAGE_PRICING_REQUIRED', 'Claude Opus 5.5 is not included in your weekly usage', undefined],
  ['RATE_LIMITED', 'Too many requests', false],
  [
    'RESOURCE_EXHAUSTED',
    "Unable to reach the model provider We're having trouble connecting to the model provider. This might be temporary - please try again in a moment.",
    false,
  ],
] as const)('the run ends with %s and %s', async (code, message, spent) => {
  const failure = JSON.stringify({ code, message })
  const place = new Place(`export const turn = () => ({ status: 'error', error: ${failure} })`)
  const running = place.start()
  const { error } = await running.prompt(await running.ready())
  expect(error).toMatchObject({ code: -32603, message })
  expect(error.data).toEqual(spent === undefined ? undefined : { usage_limit: spent })
})

test('a temporary refusal alone says nothing about a spent allowance', () => {
  expect(fromCursor({ status: 429, message: 'Slow down' }).data).toEqual({ usage_limit: false })
  expect(fromCursor({ name: 'RateLimitError', isRetryable: false }).data).toEqual({ usage_limit: false })
  expect(fromCursor({ message: 'Usage limit exceeded' }).data).toBeUndefined()
})
