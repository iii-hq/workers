import { describe, expect, it, vi } from 'vitest'
import type { ExtensionIii } from '@iii-dev/console-ui'
import { speak } from './client'

describe('speech deadlines', () => {
  it('allows two sequential 120-second attempts and time for the reply', async () => {
    const call = vi.fn()
    await speak({ call } as unknown as ExtensionIii, { text: 'Example', preset: 'sample' }, 2)
    expect(call.mock.calls[0][2].timeoutMs).toBeGreaterThan(240_000)
  })

  it('allows a full router attempt without an explicit preset', async () => {
    const call = vi.fn()
    await speak({ call } as unknown as ExtensionIii, { text: 'Example' })
    expect(call.mock.calls[0][2].timeoutMs).toBeGreaterThan(120_000)
  })
})
