// @vitest-environment jsdom
import { onRichComposer } from './rich.fixture'

onRichComposer()
await import('../../../ChatView.held-answer.test')
