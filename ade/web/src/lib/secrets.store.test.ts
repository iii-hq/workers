import { beforeEach, describe, expect, it, vi } from 'vitest'
import { functionRegistered } from '@/lib/function-presence'
import { getIiiClient } from '@/lib/iii-client'
import { type KeyInput, storeKey } from './secrets'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/function-presence', () => ({ functionRegistered: vi.fn() }))

const read = vi.fn()
const write = vi.fn()
beforeEach(() => {
  read.mockReset()
  write.mockReset().mockResolvedValue({})
  vi.mocked(functionRegistered).mockResolvedValue(true)
  const call = (id: string, payload: unknown) =>
    id === 'secrets::get' ? read(payload) : write(id, payload)
  vi.mocked(getIiiClient).mockResolvedValue({ call } as unknown as Awaited<
    ReturnType<typeof getIiiClient>
  >)
})

const store = (input: KeyInput) =>
  storeKey('MADE_UP_KEY', input, ['llm-router'], 'a made-up key')

const inputs: [string, KeyInput, string][] = [
  ['a pasted key', { mode: 'paste', value: 'made-up-value' }, 'secrets::set'],
  ['an imported key', { mode: 'import', source: 'dotenv' }, 'secrets::import'],
  ['a stored key', { mode: 'stored' }, 'secrets::access'],
  ['a variable', { mode: 'env' }, 'secrets::access'],
]

// A write replaces the whole list of workers that may read the secret.
describe('who could read a secret still can after it is stored again', () => {
  it.each(inputs)('%s: the others stay on the list', async (_, input, id) => {
    read.mockResolvedValue({ consumers: ['web', 'voice'] })
    await store(input)
    expect(write).toHaveBeenCalledWith(
      id,
      expect.objectContaining({ consumers: ['web', 'voice', 'llm-router'] }),
    )
  })

  it.each(inputs)(
    '%s: nothing is written when the list cannot be read',
    async (_, input) => {
      read.mockRejectedValue(new Error('timed out after 10000 ms'))
      await expect(store(input)).rejects.toThrow('timed out')
      expect(write).not.toHaveBeenCalled()
    },
  )

  it('a catalog that misses the worker does not count as an empty list', async () => {
    vi.mocked(functionRegistered).mockResolvedValue(false)
    read.mockResolvedValue({ consumers: ['web'] })
    await store({ mode: 'paste', value: 'made-up-value' })
    expect(write).toHaveBeenCalledWith(
      'secrets::set',
      expect.objectContaining({ consumers: ['web', 'llm-router'] }),
    )
  })

  it('a new secret is for the workers that asked', async () => {
    read.mockResolvedValue(null)
    await store({ mode: 'paste', value: 'made-up-value' })
    expect(write).toHaveBeenCalledWith(
      'secrets::set',
      expect.objectContaining({ consumers: ['llm-router'] }),
    )
  })
})
