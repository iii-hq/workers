import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))

import { realBackend } from './real'

const ask = () => realBackend.hasMessage?.('s-1', 'e_idem_m1')
let queued: { entry_id: string }[]
let range: () => unknown

beforeEach(() => {
  queued = []
  range = () => ({ messages: [{ entry_id: 'e_idem_m1' }] })
  call.mockReset().mockImplementation(async (id: string) => {
    if (id === 'harness::status') return { queued }
    if (id === 'session::messages-range') return range()
    throw new Error(`unexpected ${id}`)
  })
})
const refuse = (message: string) => () => {
  throw { code: 'invocation_failed', message }
}

it('has a message that waits in the queue', async () => {
  queued = [{ entry_id: 'e_idem_m1' }]
  range = refuse('session/entry_not_found: e_idem_m1')
  expect(await ask()).toBe(true)
})

it('has a message that is in the transcript', async () => {
  expect(await ask()).toBe(true)
})

it('does not have one that nobody wrote', async () => {
  range = refuse('session/entry_not_found: e_idem_m1')
  expect(await ask()).toBe(false)
})

it('cannot tell when the engine does not answer', async () => {
  call.mockRejectedValue(new Error('timed out'))
  expect(await ask()).toBeUndefined()
})

describe('after a break that lost the answer to a send', () => {
  const MODEL = 'openai::gpt-6-astra' as never
  const missing = refuse('session/entry_not_found: e_idem_m1')
  let asks = 0

  beforeEach(() => {
    vi.useFakeTimers()
    asks = 0
    const answer = call.getMockImplementation()
    call.mockImplementation(async (id: string) => {
      if (id === 'harness::send') throw { code: 'TIMEOUT', message: 'lost' }
      if (id === 'harness::status') asks += 1
      return answer?.(id)
    })
  })
  afterEach(() => vi.useRealTimers())

  const lose = () =>
    expect(
      realBackend.queueMessage?.('hi', MODEL, {
        sessionId: 's-1',
        messageId: 'm1',
      }),
    ).rejects.toMatchObject({ code: 'TIMEOUT' })

  it('finds a message the harness was still about to write', async () => {
    await lose()
    range = missing
    const asked = ask()
    await vi.advanceTimersByTimeAsync(3_000)
    range = () => ({ messages: [{ entry_id: 'e_idem_m1' }] })
    await vi.advanceTimersByTimeAsync(2_000)
    expect(await asked).toBe(true)
  })

  it('believes that it never arrived after a while', async () => {
    await lose()
    range = missing
    const asked = ask()
    await vi.advanceTimersByTimeAsync(10_000)
    expect(await asked).toBe(false)
    expect(asks).toBe(5)
  })
})
