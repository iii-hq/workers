// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { setHarnessCatalogForTests } from '@/lib/harnesses'
import {
  HANDOVER_READ_PAUSES_MS,
  useHandoverUnread,
} from './use-handover-unread'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))

const LIST = 'harness::harnesses::list'
const functions = (...ids: string[]) => ({
  functions: ids.map((function_id) => ({ function_id })),
})
/** Answers by function id; one without an answer fails. */
let answers: Record<string, unknown>
let unread: boolean
let unmount = () => {}
const onGivenUp = vi.fn()

async function open(picked = true) {
  const root = createRoot(document.createElement('div'))
  function Probe({ connection }: { connection: string }) {
    unread = useHandoverUnread({ picked, connection, onGivenUp })
    return null
  }
  const connect = (connection: string) =>
    act(async () => root.render(<Probe connection={connection} />))
  await connect('connected')
  unmount = () => act(() => root.unmount())
  return connect
}
const wait = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms))
const allTries = HANDOVER_READ_PAUSES_MS.reduce((sum, ms) => sum + ms, 0)

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  vi.clearAllMocks()
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
  answers = {}
  call.mockImplementation(async (id: string) => {
    if (!(id in answers)) throw new Error('down')
    return answers[id]
  })
})
afterEach(() => {
  unmount()
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('waits until both are read, and tries again by itself', async () => {
  await open()
  expect(unread).toBe(true)
  await wait(HANDOVER_READ_PAUSES_MS[0])
  expect(unread).toBe(true)
  // What the harness can do is known now, its agents aren't.
  answers['engine::functions::list'] = functions(LIST)
  await wait(HANDOVER_READ_PAUSES_MS[1])
  expect(unread).toBe(true)
  // Also an answer that lists iii alone, as the page assumed, is one.
  answers[LIST] = {}
  await wait(HANDOVER_READ_PAUSES_MS[2])
  expect(unread).toBe(false)
  expect(onGivenUp).not.toHaveBeenCalled()
})

it('lets an older harness go on, and a chat without a pick', async () => {
  answers['engine::functions::list'] = functions('harness::send')
  await open()
  await wait(HANDOVER_READ_PAUSES_MS[0])
  expect(unread).toBe(false)
  unmount()
  setChatCapabilitiesForTests(null)
  await open(false)
  expect(unread).toBe(false)
})

it('says once that it gave up, and starts again with a new connection', async () => {
  const connect = await open()
  await wait(allTries)
  expect(onGivenUp).toHaveBeenCalledOnce()
  expect(unread).toBe(true)
  const tries = call.mock.calls.length
  await wait(allTries)
  expect(call).toHaveBeenCalledTimes(tries)
  await connect('reconnecting')
  await connect('connected')
  await wait(allTries)
  expect(call.mock.calls.length).toBeGreaterThan(tries)
  expect(onGivenUp).toHaveBeenCalledOnce()
})
