import { expect, it, vi } from 'vitest'
import { fetchFunctionsCatalog } from './functions-catalog'

const rows = vi.hoisted(() => ({ functions: [] as unknown[] }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => rows }),
}))

it.each<[string, unknown, unknown]>([
  ['true', { needs_human: true }, true],
  ['false', { needs_human: false }, undefined],
  ['null', { needs_human: null }, undefined],
  ['missing', { read_only: true }, undefined],
  ['no metadata', undefined, undefined],
  ['"each_time"', { needs_human: 'each_time' }, 'each_time'],
  ['an unknown value', { needs_human: 'perhaps' }, 'each_time'],
])("reads the worker's mark: %s", async (_, metadata, needsHuman) => {
  vi.stubEnv('VITE_FUNCTIONS_LIST_CACHE_MS', '0')
  rows.functions = [{ function_id: 'mail::send', metadata }]
  const [entry] = await fetchFunctionsCatalog()
  expect(entry.needsHuman).toBe(needsHuman)
})
