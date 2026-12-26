// What the person reads when their answer to an item reached no one, or nobody said that it did.
import type { ExtensionIii } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { respond } from './api'
import { whyNotSent, whyNotTaken } from './api-company'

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
  it('says "Not sent" only of what surely did not reach the agent', () => {
    const agent = { source: 'harness' }
    const nothing = 'Nothing was decided: the machine did not respond. Try again.'
    expect(whyNotSent(agent, { code: 'provider_unavailable', message: 'x' })).toBe('Not sent: this agent is offline.')
    expect(whyNotSent(agent, { code: 'failed', message: nothing })).toBe('Not sent: the machine did not respond. Try again.')
    expect(whyNotSent(agent, { code: 'not_open', message: 'This item is already closed.' })).toBe('Not sent: This item is already closed.')
    expect(whyNotTaken(agent, { status: 'refused', reason: 'failed', message: nothing }, '')).toBe('Not sent: the machine did not respond. Try again.')
    // The machine lost the reply of the agent, or a terminal took part of it.
    expect(whyNotSent(agent, { code: 'database_error', message: 'x' })).not.toContain('Not sent')
    expect(whyNotSent(agent, new Error('iii is not connected'))).not.toContain('Not sent')
    expect(whyNotTaken(agent, { status: 'failed', reason: 'tmux_failed', message: 'no pane' }, '')).toBe('no pane')
    // What the machine answers for itself was sent to no one.
    expect(whyNotTaken({ source: 'control-plane' }, { status: 'refused', message: 'It is not ready.' }, '')).toBe('It is not ready.')
  })
})
