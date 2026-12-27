import { beforeEach, expect, it, vi } from 'vitest'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))

import { realBackend } from './real'

const clear = () => realBackend.clearSession?.('s-1', 'm1')

beforeEach(() => {
  call.mockReset().mockResolvedValue({ session_id: 's-1', cleared: true })
})

// Prevents: a `/clear` with more in it, which the harness takes for a prompt,
// and one that a retry draws twice.
it('sends the command alone, under a key of its message', async () => {
  expect(await clear()).toBeNull()
  expect(call).toHaveBeenCalledExactlyOnceWith(
    'harness::send',
    { session_id: 's-1', message: '/clear', idempotency_key: 'm1_clear' },
    { timeoutMs: 60_000 },
  )
})

// Prevents: a row that Stop and Remove can't find in the queue.
it('answers with its row when it waits in the queue', async () => {
  call.mockResolvedValue({ session_id: 's-1', queued: true })
  expect(await clear()).toMatchObject({
    id: 'e_idem_m1_clear',
    text: '/clear',
    channel: 'direct',
  })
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
