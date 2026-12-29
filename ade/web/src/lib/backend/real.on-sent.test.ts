import { beforeEach, expect, it, vi } from 'vitest'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call,
    browserId: 'b',
    on: () => () => {},
    observe: () => () => {},
    registerFunction: () => ({ unregister: () => {} }),
    registerTrigger: () => ({ unregister: () => {} }),
    addConnectionStateListener: () => () => {},
  }),
}))

import { realBackend } from './real'

let answer: { resolve: (v: unknown) => void; reject: (e: Error) => void }
beforeEach(() => {
  call.mockReset().mockImplementation((id: string) =>
    id === 'harness::send'
      ? new Promise((resolve, reject) => {
          answer = { resolve, reject }
        })
      : Promise.resolve({}),
  )
})

/** Sends, and stops while the harness has not answered. */
async function sendAndStop() {
  const onSent = vi.fn()
  const onSendFailed = vi.fn()
  const controller = new AbortController()
  const events = realBackend.stream('hi', 'openai::one' as never, {
    sessionId: 's-1',
    messageId: 'm-1',
    signal: controller.signal,
    onSent,
    onSendFailed,
  })
  const over = events[Symbol.asyncIterator]().next()
  await vi.waitFor(() =>
    expect(call).toHaveBeenCalledWith('harness::send', expect.anything()),
  )
  controller.abort()
  await over
  expect(onSent).not.toHaveBeenCalled()
  return { onSent, onSendFailed }
}
const settled = () => new Promise((resolve) => setTimeout(resolve))

it('says that the harness has the message, also after a Stop', async () => {
  const { onSent, onSendFailed } = await sendAndStop()
  answer.resolve({ session_id: 's-1', turn_id: 't-1', accepted: true })
  await settled()
  expect(onSent).toHaveBeenCalledOnce()
  expect(onSendFailed).not.toHaveBeenCalled()
})

it('does not say so of a message that was refused', async () => {
  const { onSent, onSendFailed } = await sendAndStop()
  answer.reject(new Error('down'))
  await settled()
  expect(onSent).not.toHaveBeenCalled()
  expect(onSendFailed).toHaveBeenCalledOnce()
})
