import { createTestHost } from '@iii-dev/native-ui/testing'
import { expect, inject, it } from 'vitest'

it('opens, and says what to do', async () => {
  const host = await createTestHost({ bundle: inject('bundle'), ns: 'canvas' })
  try {
    await host.mount('root')
    expect(host.find('empty')).toMatchObject({ type: 'EmptyState', props: { title: 'No screens yet' } })
    expect([host.exceptions, host.violations, host.errors]).toEqual([[], [], []])
  } finally {
    host.dispose()
  }
})
