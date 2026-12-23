// What the person reads when their answer to an item reached no one, or nobody said that it did.
import type { ExtensionIii } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { respond } from './api'

const refusedWith = (cause: unknown) => {
  const iii = { call: () => Promise.reject(cause) } as unknown as ExtensionIii
  return respond(iii, 'default:harness:attention:x', 'approve').then(
    () => 'taken',
    (error: { message: string }) => error.message,
  )
}

describe('an answer to an item', () => {
  it('that nobody answered is said to be neither taken nor not', async () => {
    for (const code of ['TIMEOUT', 'timeout', 'invocation_stopped']) {
      const said = await refusedWith(
        Object.assign(new Error('Invocation timed out after 300000ms: control-plane::attention::respond'), { code }),
      )
      expect(said).toContain('may or may not have counted')
      expect(said).not.toContain('::')
    }
  })
  it('that reached no control plane decided nothing', async () => {
    expect(await refusedWith({ code: 'function_not_found', message: 'control-plane::attention::respond' })).toMatch(
      /^Nothing was decided/,
    )
  })
  it('keeps the words of the control plane', async () => {
    expect(await refusedWith({ code: 'not_open', message: 'This item is already closed.' })).toBe(
      'This item is already closed.',
    )
  })
})
