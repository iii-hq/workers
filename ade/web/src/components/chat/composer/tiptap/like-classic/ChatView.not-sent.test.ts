// @vitest-environment jsdom
import { onRichComposer } from './rich.fixture'

onRichComposer()
await import('../../../ChatView.not-sent.test')
