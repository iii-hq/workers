import { expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import { fetchConsoleConfigValue } from './console-config'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

const refusedWith = (failure: unknown) =>
  vi.mocked(getIiiClient).mockResolvedValue({
    call: vi.fn().mockRejectedValue(failure),
  } as unknown as Awaited<ReturnType<typeof getIiiClient>>)

it('knows a missing configuration worker from any other failure, as the SDK sends them', async () => {
  refusedWith({ code: 'function_not_found', message: 'no such function' })
  expect(await fetchConsoleConfigValue()).toBeNull()

  refusedWith({ code: 'timeout', message: 'took too long' })
  await expect(fetchConsoleConfigValue()).rejects.toThrow(
    'timeout: took too long',
  )
})
