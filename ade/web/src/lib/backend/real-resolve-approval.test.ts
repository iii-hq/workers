import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import { realBackend } from './real'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

describe('approval::resolve request', () => {
  const call = vi.fn()
  const resolve = (
    ...args: Parameters<NonNullable<typeof realBackend.resolveApproval>>
  ) => {
    if (!realBackend.resolveApproval) throw new Error('not registered')
    return realBackend.resolveApproval(...args)
  }
  beforeEach(() => {
    call.mockReset().mockResolvedValue({})
    vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  })

  it('sends the namespace when given', async () => {
    await resolve('s', 'c', 'allow', { namespace: 'laptop' })
    expect(call).toHaveBeenCalledExactlyOnceWith('approval::resolve', {
      session_id: 's',
      function_call_id: 'c',
      decision: 'allow',
      namespace: 'laptop',
    })
  })

  it('sends the hold the person read, and says when it is not the one waiting', async () => {
    await resolve('s', 'c', 'deny', { pendingAt: 1_700 })
    expect(call.mock.calls[0]?.[1]).toMatchObject({ pending_at: 1_700 })
    call.mockResolvedValue({ resolved: false })
    await expect(
      resolve('s', 'c', 'allow', { pendingAt: 1_700 }),
    ).rejects.toThrow('changed since you read it')
  })

  it('omits the namespace when undefined', async () => {
    await resolve('s', 'c', 'deny', { namespace: undefined })
    await resolve('s', 'c', 'deny')
    for (const [, body] of call.mock.calls) {
      expect(body).not.toHaveProperty('namespace')
      expect(body).not.toHaveProperty('pending_at')
    }
  })
})
