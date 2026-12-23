import { beforeEach, describe, expect, it, vi } from 'vitest'
import { readRegistrySearch } from './registry-search'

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
    [{ registry_search: false }, 'disabled'],
    [{ registry_search: true }, 'automatic'],
    [{}, 'automatic'],
    [{ registry_search: 'false' }, 'invalid'],
    [{ registry_search: null }, 'invalid'],
    [null, 'unreadable'],
    [[], 'unreadable'],
  ] as const)(
    'reads the Directory setting from %j',
    async (value, expected) => {
      call
        .mockResolvedValueOnce({ configurations: [renamed] })
        .mockResolvedValueOnce({ value })
      expect(await readRegistrySearch()).toBe(expected)
      expect(call).toHaveBeenNthCalledWith(
        2,
        'configuration::get',
        { id: renamed.id },
        expect.anything(),
      )
    },
  )
  it('distinguishes a missing Directory from multiple matches without picking one', async () => {
    call.mockResolvedValueOnce({ configurations: [] })
    expect(await readRegistrySearch()).toBe('missing')
    call.mockResolvedValueOnce({
      configurations: [renamed, { id: 'iii-directory' }],
    })
    expect(await readRegistrySearch()).toBe('ambiguous')
    expect(call).toHaveBeenCalledTimes(2)
  })
  it('distinguishes a timeout from an unreadable setting without exposing error details', async () => {
    call.mockRejectedValueOnce({ code: 'TIMEOUT' })
    expect(await readRegistrySearch()).toBe('timeout')
    call
      .mockResolvedValueOnce({ configurations: [renamed] })
      .mockRejectedValueOnce(new Error('private details'))
    expect(await readRegistrySearch()).toBe('unreadable')
  })
})
