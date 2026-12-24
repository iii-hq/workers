import { beforeEach, describe, expect, it, vi } from 'vitest'
import { readRegistrySearch } from './registry-search'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))
const renamed = { id: 'development-directory' }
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
    'reads the current project’s Directory setting from %j',
    async (value, expected) => {
      call.mockResolvedValueOnce(renamed).mockResolvedValueOnce({ value })
      expect(await readRegistrySearch()).toBe(expected)
      expect(call.mock.calls).toEqual([
        ['directory::configuration-id', {}, expect.anything()],
        ['configuration::get', { id: renamed.id }, expect.anything()],
      ])
    },
  )
  it('never uses the only global match when the local Directory is absent or too old', async () => {
    call.mockImplementation(async (fn: string) => {
      if (fn === 'configuration::list')
        return {
          configurations: [
            { id: 'other-project', metadata: { ui_form: 'iii-directory' } },
          ],
        }
      if (fn === 'configuration::get')
        return { value: { registry_search: true } }
      throw { code: 'function_not_found' }
    })
    expect(await readRegistrySearch()).toBe('missing')
    expect(call.mock.calls.map(([fn]) => fn)).toEqual([
      'directory::configuration-id',
    ])
  })
  it.each([null, {}, { id: ' ' }])(
    'rejects invalid identity %j without reading any settings',
    async (identity) => {
      call.mockResolvedValueOnce(identity)
      expect(await readRegistrySearch()).toBe('unreadable')
      expect(call).toHaveBeenCalledTimes(1)
    },
  )
  it('distinguishes a timeout from an unreadable setting without exposing error details', async () => {
    call.mockRejectedValueOnce({ code: 'TIMEOUT' })
    expect(await readRegistrySearch()).toBe('timeout')
    call
      .mockResolvedValueOnce(renamed)
      .mockRejectedValueOnce(new Error('private details'))
    expect(await readRegistrySearch()).toBe('unreadable')
  })
})
