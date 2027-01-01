// @vitest-environment jsdom
import { onRichComposer } from './rich.fixture'

await onRichComposer()
await import('../../../Composer.finish-first.test')
