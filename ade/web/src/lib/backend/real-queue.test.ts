import { beforeEach, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import { realBackend } from './real'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

const call = vi.fn()
let connection: (state: string) => void
const offConnection = vi.fn()

beforeEach(() => {
  call.mockReset()
  offConnection.mockReset()
  vi.mocked(getIiiClient).mockResolvedValue({
    browserId: 'test',
    call,
    on: () => () => {},
    observe: () => () => {},
    addConnectionStateListener: (listener: typeof connection) => {
      connection = listener
      return offConnection
    },
  } as never)
})

it('a queue that could not be read is not an empty one', async () => {
  call.mockRejectedValue({ code: 'connection_lost', message: 'lost' })
  await expect(realBackend.listQueued?.('s')).rejects.toMatchObject({
    code: 'connection_lost',
  })
  call.mockResolvedValue(null)
  await expect(realBackend.listQueued?.('s')).resolves.toEqual([])
})

it('asks for the queue again after a reconnect, until it is let go', async () => {
  const onEvent = vi.fn()
  const off = realBackend.onQueuedMessage?.('s', onEvent)
  await vi.waitFor(() => expect(connection).toBeDefined())
  connection('reconnecting')
  expect(onEvent).not.toHaveBeenCalled()
  connection('connected')
  expect(onEvent).toHaveBeenCalledOnce()
  off?.()
  expect(offConnection).toHaveBeenCalledOnce()
})
