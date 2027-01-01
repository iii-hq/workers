import { expect, test } from 'vitest'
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
  expect(await ended('{}')).toEqual({ usage_limit: false })
  expect(await ended('{ isRetryable: true, rateLimit: { limit: 5 } }')).toEqual({ usage_limit: false })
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
