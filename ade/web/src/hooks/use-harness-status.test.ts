import { describe, expect, it, vi } from 'vitest'
import type { IiiClient } from '@/lib/iii-client'
import { addHarnessToCompose } from './use-harness-status'

// The add first waits for compose::add to be registered, which reads the
// engine; here it already is.
vi.mock('@/lib/onboarding/functions', () => ({
  awaitFunctions: vi.fn().mockResolvedValue(undefined),
}))

describe('addHarnessToCompose', () => {
  it('adds harness through the Compose control plane', async () => {
    const call = vi.fn().mockResolvedValue({ status: 'started' })
    const client = { call } as unknown as Pick<IiiClient, 'call'>

    await addHarnessToCompose(client)

    expect(call).toHaveBeenCalledOnce()
    expect(call).toHaveBeenCalledWith('compose::add', {
      workers: ['harness'],
    })
  })
})
