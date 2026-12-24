// @vitest-environment jsdom
import { onRichComposer } from './rich.fixture'

onRichComposer()
await import('../../../Composer.hold-submit.test')
