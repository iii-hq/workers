// @vitest-environment jsdom
import { onRichComposer } from './rich.fixture'

// The test's own mocks have to reach the pickers the composer draws, so it is
// loaded before the composer.
await onRichComposer(() => import('../../../ChatView.folder-row.test'))
