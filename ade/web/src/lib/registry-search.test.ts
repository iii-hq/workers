import { beforeEach, describe, expect, it, vi } from 'vitest'
import { automaticRegistrySearch } from './registry-search'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))
const renamed = {
  id: 'development-directory',
  metadata: { ui_form: 'iii-directory' },
}
beforeEach(() => {
  call.mockReset()
})
describe('automatic provider lookup', () => {
  it.each([
    [{ registry_search: false }, false],
    [{ registry_search: true }, true],
    [{}, true],
    [{ registry_search: 'false' }, false],
    [null, false],
    [[], false],
  ] as const)(
    'reads the Directory setting from %j',
    async (value, expected) => {
      call
        .mockResolvedValueOnce({ configurations: [renamed] })
        .mockResolvedValueOnce({ value })
      expect(await automaticRegistrySearch()).toBe(expected)
      expect(call).toHaveBeenNthCalledWith(
        2,
        'configuration::get',
        { id: renamed.id, raw: true },
        expect.anything(),
      )
    },
  )
  it('never picks an arbitrary instance or guesses when the Directory is missing', async () => {
    for (const configurations of [[], [renamed, { id: 'iii-directory' }]]) {
      call.mockResolvedValueOnce({ configurations })
      expect(await automaticRegistrySearch()).toBe(false)
    }
    expect(call).toHaveBeenCalledTimes(2)
  })
  it('leaves a failed read to a manual search', async () => {
    call
      .mockResolvedValueOnce({ configurations: [{ id: 'iii-directory' }] })
      .mockRejectedValueOnce(new Error('offline'))
    expect(await automaticRegistrySearch()).toBe(false)
  })
})
