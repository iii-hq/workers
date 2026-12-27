import { beforeEach, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({ setting: vi.fn(), call: vi.fn() }))
vi.mock('@/lib/registry-search', () => ({ readRegistrySearch: mocks.setting }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: mocks.call }),
}))

import { installableWorkers } from './installable-workers'

let functions: { function_id: string }[]
let search: (query: string) => { name: string }[]
beforeEach(() => {
  functions = [{ function_id: 'compose::add' }]
  // The registry searches in descriptions too.
  search = () => [{ name: 'pr-watcher' }, { name: 'github' }]
  mocks.setting.mockReset().mockResolvedValue('automatic')
  mocks.call
    .mockReset()
    .mockImplementation(async (id: string, input: { query: string }) =>
      id === 'ade::compose::search'
        ? { workers: search(input.query) }
        : { functions },
    )
})
const found = async () => [...(await installableWorkers(['github', 'gitlab']))]

it('finds those the registry has under this very name', async () => {
  expect(await found()).toEqual(['github'])
})

it('finds none without a Compose daemon to add them', async () => {
  functions = []
  expect(await found()).toEqual([])
})

it('asks nothing while the registry is switched off', async () => {
  mocks.setting.mockResolvedValue('disabled')
  expect(await found()).toEqual([])
  expect(mocks.call).not.toHaveBeenCalled()
})

it('leaves out only the one it can’t tell about', async () => {
  search = (query) => {
    if (query === 'gitlab') throw new Error('timeout')
    return [{ name: 'github' }]
  }
  expect(await found()).toEqual(['github'])
  mocks.call.mockRejectedValue(new Error('gone'))
  expect(await found()).toEqual([])
})
