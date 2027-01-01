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

  it('omits the namespace when undefined', async () => {
    await resolve('s', 'c', 'deny', { namespace: undefined })
    await resolve('s', 'c', 'deny')
    for (const [, body] of call.mock.calls) {
      expect(body).not.toHaveProperty('namespace')
    }
  })

  it('names the request by its pending_at when given and omits it otherwise', async () => {
    await resolve('s', 'c', 'allow', { pendingAt: 7 })
    await resolve('s', 'c', 'deny')
    expect(call.mock.calls.map(([, body]) => body)).toEqual([
      {
        session_id: 's',
        function_call_id: 'c',
        decision: 'allow',
        pending_at: 7,
      },
      { session_id: 's', function_call_id: 'c', decision: 'deny' },
    ])
  })

  it('sends the person’s reason with a denial, and with nothing else', async () => {
    await resolve('s', 'c', 'deny', { reason: 'Use staging' })
    await resolve('s', 'c', 'allow', { reason: 'Use staging' })
    expect(call.mock.calls.map(([, body]) => body.reason)).toEqual([
      'Use staging',
      undefined,
    ])
  })

  it('rejects when the answer decided nothing', async () => {
    call.mockResolvedValue({ resolved: false })
    await expect(resolve('s', 'c', 'allow', { pendingAt: 7 })).rejects.toThrow(
      'no longer waiting',
    )
    call.mockResolvedValue({ resolved: true })
    await expect(resolve('s', 'c', 'allow')).resolves.toBeUndefined()
  })
})
