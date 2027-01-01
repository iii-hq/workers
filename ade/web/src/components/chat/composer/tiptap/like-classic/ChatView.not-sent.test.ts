// @vitest-environment jsdom
import { vi } from 'vitest'
import { onRichComposer } from './rich.fixture'

// The rich composer loads before that test's own mock, and what it brings
// along would keep the real client.
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async (fn: string) =>
      fn === 'directory::skills::get'
        ? { id: 'review', title: 'Review', body: 'Read the patch.' }
        : null,
  }),
}))

await onRichComposer()
await import('../../../ChatView.not-sent.test')
