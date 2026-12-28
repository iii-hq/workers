import { expect, it, vi } from 'vitest'
import { fetchFunctionsCatalog } from './functions-catalog'

const rows = vi.hoisted(() => ({ functions: [] as unknown[] }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => rows }),
}))

it.each<[string, unknown, object]>([
  ['true', { needs_human: true }, { needsHuman: true }],
  ['false', { needs_human: false }, { needsNobody: true }],
  ['null', { needs_human: null }, {}],
  ['missing', { read_only: true }, {}],
  ['no metadata', undefined, {}],
  ['"each_time"', { needs_human: 'each_time' }, { needsHuman: 'each_time' }],
  ['an unknown value', { needs_human: 'perhaps' }, { needsHuman: 'each_time' }],
])("reads the worker's mark: %s", async (_, metadata, mark) => {
  vi.stubEnv('VITE_FUNCTIONS_LIST_CACHE_MS', '0')
  rows.functions = [{ function_id: 'mail::send', metadata }]
  const [entry] = await fetchFunctionsCatalog()
  expect(entry).toEqual({ id: 'mail::send', description: '', ...mark })
})

it('keeps the namespace: one id may be in several', async () => {
  vi.stubEnv('VITE_FUNCTIONS_LIST_CACHE_MS', '0')
  rows.functions = [
    { function_id: 'mail::send', namespace: 'laptop' },
    { function_id: 'mail::send', namespace: 'desk' },
    { function_id: 'mail::send' },
  ]
  const entries = await fetchFunctionsCatalog()
  expect(entries.map((entry) => entry.namespace)).toEqual([
    'laptop',
    'desk',
    undefined,
  ])
})

it('asks the engine again when told to, and keeps what it said otherwise', async () => {
  vi.stubEnv('VITE_FUNCTIONS_LIST_CACHE_MS', '60000')
  const marked = async (needs_human: boolean, fresh?: boolean) => {
    rows.functions = [{ function_id: 'mail::send', metadata: { needs_human } }]
    return (await fetchFunctionsCatalog({ fresh }))[0]
  }
  expect(await marked(false, true)).toMatchObject({ needsNobody: true })
  expect(await marked(true)).toMatchObject({ needsNobody: true })
  expect(await marked(true, true)).toMatchObject({ needsHuman: true })
})
