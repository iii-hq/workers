import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  readEngineFunctions,
  resetEngineFunctionsForTests,
} from './engine-functions'
import { storeKey } from './secrets'

const call = vi.fn()
// No `observe`, as behind rbac-proxy: nobody says when the list changes.
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))

let running: string[] = []

beforeEach(() => {
  vi.useFakeTimers()
  call.mockReset()
  call.mockImplementation(async (fn: string) => {
    if (fn === 'engine::functions::list')
      return { functions: running.map((function_id) => ({ function_id })) }
    if (fn === 'secrets::get') return { consumers: ['llm-router'] }
    return {}
  })
})

afterEach(() => {
  resetEngineFunctionsForTests()
  vi.useRealTimers()
})

it('keeps who may read a key, also right after the secrets worker started', async () => {
  running = []
  await readEngineFunctions()
  running = ['secrets::get', 'secrets::set']

  await storeKey(
    'A_KEY',
    { mode: 'paste', value: 'made-up' },
    ['voice'],
    'test',
  )

  expect(call).toHaveBeenCalledWith(
    'secrets::set',
    expect.objectContaining({
      consumers: expect.arrayContaining(['llm-router', 'voice']),
    }),
    expect.anything(),
  )
})
