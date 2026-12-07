import { describe, expect, it, vi } from 'vitest'
import type { IiiClient } from '@/lib/iii-client'
import { addHarnessToCompose } from './use-harness-status'

// The wait for `compose::add` reads the function registry through the shared
// client: without an engine it never answers, with one it reads a real stack.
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
