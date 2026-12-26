// @vitest-environment jsdom
import { vi } from 'vitest'
import { onRichComposer } from './rich.fixture'

await onRichComposer()
// The test's own mocks have to reach the pickers the composer draws, so the
// composer is loaded once more, after them.
vi.resetModules()
await import('../../../ChatView.folder-row.test')
await import('../RichComposer')
