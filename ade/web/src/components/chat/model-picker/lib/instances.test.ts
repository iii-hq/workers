import { describe, expect, it } from 'vitest'
import { BUILT_IN_HARNESS } from '@/lib/harnesses'
import {
  isProviderInstancePickerReady,
  providerInstanceEntry,
} from './instances'

const models = [{ slug: 'a::1', name: 'One' }]
const codex = { ...BUILT_IN_HARNESS, id: 'acp-codex', name: 'Codex' }

describe('a harness as the picker sees it', () => {
  it('can be picked from when it is ready', () => {
    const entry = providerInstanceEntry(
      codex,
      { models, state: 'ready' },
      'iii',
    )
    expect(entry).toMatchObject({ instanceId: 'acp-codex', status: 'ready' })
    expect(entry.snapshot.message).toBeUndefined()
    expect(isProviderInstancePickerReady(entry)).toBe(true)
  })

  it('keeps offering the last list when it stops answering, and says so', () => {
    const entry = providerInstanceEntry(
      codex,
      { models, state: 'failed' },
      'iii',
    )
    expect(isProviderInstancePickerReady(entry)).toBe(true)
    expect(entry.snapshot.message).toContain('Codex did not answer')
  })

  it('says what a signed-out one needs, and offers nothing', () => {
    const entry = providerInstanceEntry(
      { ...codex, state: 'sign_in', detail: 'Sign in first' },
      { models, state: 'ready' },
      'iii',
    )
    expect(isProviderInstancePickerReady(entry)).toBe(false)
    expect(entry.snapshot).toMatchObject({
      message: 'Sign in first',
      signedOut: true,
    })
  })
})
