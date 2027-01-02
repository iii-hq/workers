import { beforeEach, expect, it, vi } from 'vitest'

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
