import { beforeEach, expect, it, vi } from 'vitest'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))

import { realBackend } from './real'

const clear = () => realBackend.clearSession?.('s-1', 'm1_clear')

beforeEach(() => {
  call.mockReset().mockResolvedValue({ session_id: 's-1', cleared: true })
})

// Prevents: a `/clear` with more in it, which the harness takes for a prompt,
// one that a retry draws twice, and one that a restart or a Stop does not hold.
it('sends the command alone, under its key, to be held like a message', async () => {
  expect(await clear()).toBe(false)
  expect(call).toHaveBeenCalledExactlyOnceWith(
    'harness::send',
    {
      session_id: 's-1',
      message: '/clear',
      idempotency_key: 'm1_clear',
      options: { hold_on_restart: true },
    },
    { timeoutMs: 60_000 },
  )
})

// Prevents: a `/clear` in the queue that the strip does not show.
it('says when it waits in the queue', async () => {
  call.mockResolvedValue({ session_id: 's-1', queued: true })
  expect(await clear()).toBe(true)
})

// Prevents: a refusal shown as JSON.
it('gives the reason of a refusal in the words of the harness', async () => {
  const message = 'This chat waits for your answer.'
  call.mockRejectedValue({
    code: 'invocation_failed',
    message: JSON.stringify({
      code: 'clear_refused',
      message,
      reason: 'open_card',
      session_id: 's-1',
    }),
  })
  await expect(clear()).rejects.toThrow(new Error(message))
})
