import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { engineReturned } from '@/lib/engine-return'
import { getIiiClient } from '@/lib/iii-client'
import { realBackend } from './real'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

const call = vi.fn()
let status: object | null
let answer: (response: object) => void
let abort: AbortController
let over: boolean

const settle = () => new Promise((resolve) => setTimeout(resolve))

/** A message on its way, whose turn's last event never comes. */
beforeEach(async () => {
  over = false
  abort = new AbortController()
  status = { turn_id: 't-1', status: 'running' }
  call.mockReset().mockImplementation((id: string) => {
    if (id === 'harness::send')
      return new Promise((resolve) => {
        answer = resolve
      })
    return Promise.resolve(id === 'harness::status' ? status : {})
  })
  vi.mocked(getIiiClient).mockResolvedValue({
    browserId: 'b',
    call,
    on: () => () => {},
    observe: () => () => {},
  } as never)
  const stream = realBackend.stream('hi', 'openai::gpt-6-astra' as never, {
    sessionId: 's-1',
    messageId: 'm-1',
    approvalGateAvailable: false,
    signal: abort.signal,
  })
  void (async () => {
    for await (const _ of stream);
    over = true
  })()
  await settle()
})
afterEach(() => {
  abort.abort()
  vi.useRealTimers()
})

const accept = async () => {
  answer({ session_id: 's-1', turn_id: 't-1', accepted: true })
  await settle()
}
const back = async () => {
  engineReturned()
  await settle()
}

it('an answer that ended during a break ends the stream', async () => {
  await accept()
  await back()
  expect(over).toBe(false)
  status = { turn_id: 't-1', status: 'completed' }
  await back()
  expect(over).toBe(true)
})

it('finds the end when the first status read on return fails', async () => {
  await accept()
  vi.useFakeTimers()
  status = { turn_id: 't-1', status: 'completed' }
  call.mockRejectedValueOnce(new Error('busy'))
  engineReturned()
  await vi.advanceTimersByTimeAsync(999)
  expect(over).toBe(false)
  await vi.advanceTimersByTimeAsync(1)
  expect(over).toBe(true)
})

it('goes on while the message still waits its turn', async () => {
  await accept()
  status = { turn_id: 't-0', status: 'completed', queued: [{ id: 'q' }] }
  await back()
  expect(over).toBe(false)
})

it('takes no earlier turn for its own while the send is unanswered', async () => {
  status = { turn_id: 't-0', status: 'completed' }
  await back()
  expect(over).toBe(false)
})

it('goes on with a session that observes: it is notified later', async () => {
  await accept()
  status = { turn_id: 't-1', status: 'completed', observing: true }
  await back()
  expect(over).toBe(false)
})
