/**
 * What the SDK's test host imports as `quickjs-emscripten`, in a browser: the same release build of QuickJS, with
 * its WebAssembly inside this script. Nothing is fetched, so the page that runs it can forbid every connection.
 */

import releaseSync from '@jitl/quickjs-wasmfile-release-sync'
import wasm from '@jitl/quickjs-wasmfile-release-sync/wasm'
import { newQuickJSWASMModuleFromVariant, newVariant } from 'quickjs-emscripten-core'

let loading
export function getQuickJS() {
  loading ??= newQuickJSWASMModuleFromVariant(newVariant(releaseSync, { wasmBinary: wasm.buffer }))
  return loading
}
