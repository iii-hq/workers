import { beforeEach, describe, expect, it, vi } from 'vitest'

const askEngineFunctions = vi.fn()
vi.mock('./engine-functions', () => ({
  askEngineFunctions: (...args: unknown[]) => askEngineFunctions(...args),
}))

import { functionRegistered } from './function-presence'

describe('functionRegistered', () => {
  beforeEach(() => {
    askEngineFunctions.mockReset()
  })

  it('asks for that one function, not for a longer id that starts the same', async () => {
    askEngineFunctions.mockResolvedValue({
      functions: [
        { function_id: 'shell::workspace::validate' },
        { function_id: 'shell::workspace::validate-all' },
      ],
    })
    await expect(
      functionRegistered('shell::workspace::validate'),
    ).resolves.toBe(true)
    expect(askEngineFunctions).toHaveBeenCalledWith({
      prefix: 'shell::workspace::validate',
    })
    await expect(functionRegistered('shell::workspace::val')).resolves.toBe(
      false,
    )
  })

  /** Prevents: a console that stops calling anything because the catalog
   * read itself failed — the caller keeps its old behaviour and surfaces its
   * own error instead. */
  it('fails open when the catalog cannot be read', async () => {
    askEngineFunctions.mockRejectedValue(new Error('engine unreachable'))
    await expect(functionRegistered('worker::list')).resolves.toBe(true)
  })
})
