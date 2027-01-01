// node build.mjs [--watch] → dist/native.js, embedded by src/native_ui.rs
// (build.rs runs this when the sources are newer than the bundle).
// node build.mjs --screens [--watch] → dist-screens/native.js, the pages in
// work: only a debug build of the worker with III_STORAGE_SCREENS serves them.
import { buildNativeUi } from '@iii-dev/native-ui/build'

const screens = process.argv.includes('--screens')
const outfile = screens ? 'dist-screens/native.js' : 'dist/native.js'
const result = await buildNativeUi({
  entry: screens ? 'src/screens.tsx' : 'src/app.tsx',
  outfile,
  ns: 'storage',
  // The pages have most of the SDK in them and little room under the build's 128 KiB.
  dropUnusedTypes: screens,
  watch: process.argv.includes('--watch'),
})
if (result.sha256) console.log(`${outfile}: ${result.bytes} bytes, sha256 ${result.sha256}`)
