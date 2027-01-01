import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { everySessionDoorbell } from './every-session-doorbell'

const getIiiClient = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({ getIiiClient }))

beforeEach(() => vi.useFakeTimers())
afterEach(() => {
  vi.useRealTimers()
  getIiiClient.mockReset()
})

it('starts once the engine is there, though it was not at first', async () => {
  let connected = (_: string) => {}
  const offConnection = vi.fn()
  getIiiClient.mockRejectedValueOnce(new Error('no engine')).mockResolvedValue({
    addConnectionStateListener: (listen: typeof connected) => {
      connected = listen
      return offConnection
    },
  })
  const off = vi.fn()
  const start = vi.fn(() => off)
  const onEvent = vi.fn()
  const stop = everySessionDoorbell(start)(onEvent)
  await vi.advanceTimersByTimeAsync(0)
  expect(start).not.toHaveBeenCalled()
  await vi.advanceTimersByTimeAsync(2_000)
  expect(start).toHaveBeenCalledOnce()
  connected('connected')
  expect(onEvent).toHaveBeenCalledOnce()
  stop()
  expect(off).toHaveBeenCalledOnce()
  expect(offConnection).toHaveBeenCalledOnce()
})

it('asks no more once it was stopped', async () => {
  getIiiClient.mockRejectedValue(new Error('no engine'))
  const stop = everySessionDoorbell(() => () => {})(() => {})
  await vi.advanceTimersByTimeAsync(0)
  stop()
  await vi.advanceTimersByTimeAsync(120_000)
  expect(getIiiClient).toHaveBeenCalledOnce()
})
