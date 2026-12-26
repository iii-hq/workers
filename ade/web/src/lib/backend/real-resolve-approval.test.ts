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

  it.each([
    ['approved', 'It was already approved.'],
    ['ran', 'It was already approved, and it ran.'],
    ['denied', 'It was already denied.'],
    ['of a newer gate', 'Nothing was decided: '],
  ])('says the decision that came first: %s', async (standing, said) => {
    call.mockResolvedValue({ resolved: false, standing })
    await expect(
      resolve('s', 'c', 'deny', { pendingAt: 1_700 }),
    ).rejects.toThrow(said)
  })

  it.each([
    [{ code: 'function_not_found', message: 'approval::resolve' }, 'Nothing'],
    [
      {
        code: 'invocation_failed',
        message:
          'handler error: approval/harness_unavailable: harness::function::resolve failed: remote error (function_not_found): x',
      },
      'Nothing',
    ],
    [Object.assign(new Error('no reply'), { code: 'TIMEOUT' }), 'may or may'],
    [{ code: 'invocation_stopped', message: 'the worker left' }, 'may or may'],
    // The gate's own call ran out of time.
    [
      {
        code: 'invocation_failed',
        message:
          'handler error: approval/harness_unavailable: harness::function::resolve failed: invocation timed out',
      },
      'may or may',
    ],
  ])('says what happened to an answer nobody took: %o', async (error, said) => {
    const log = vi.spyOn(console, 'error').mockImplementation(() => {})
    call.mockRejectedValue(error)
    const text = await resolve('s', 'c', 'allow', { pendingAt: 1_700 }).then(
      () => 'decided',
      (refusal: Error) => refusal.message,
    )
    log.mockRestore()
    expect(text).toContain(said)
    expect(text).toMatch(/try again/i)
    expect(text).not.toMatch(/::|error|invocation|TIMEOUT|approval/)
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
