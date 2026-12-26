// @vitest-environment jsdom
import { onRichComposer } from './rich.fixture'

await onRichComposer()
await import('../../../questions/answer-box.test')
