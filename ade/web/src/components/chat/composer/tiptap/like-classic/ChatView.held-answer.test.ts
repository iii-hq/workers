// @vitest-environment jsdom
import { onRichComposer } from './rich.fixture'

await onRichComposer()
await import('../../../ChatView.held-answer.test')
