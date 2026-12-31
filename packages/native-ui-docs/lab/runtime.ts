/**
 * The SDK as one script, for the apps the lab compiles: the modules an app and its compiled JSX import, in a
 * global (compile.mjs reads them from there). Built by scripts/build-lab.mjs; it runs in the native-ui VM, before
 * the app, so it has only what that VM has.
 */

import * as app from '@iii-dev/native-ui'
import * as renderer from '@iii-dev/native-ui/renderer'

Object.defineProperty(globalThis, '__III_NATIVE_UI__', { value: Object.freeze({ app, renderer }), configurable: true })
