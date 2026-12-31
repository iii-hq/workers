// node build.mjs [--watch] → dist/native.js, embedded by src/native_ui.rs
// (build.rs runs this when the sources are newer than the bundle).
import { buildNativeUi } from '@iii-dev/native-ui/build'

const result = await buildNativeUi({
  entry: 'src/app.tsx',
  outfile: 'dist/native.js',
  ns: 'chat-client',
  // What only the build and the tests read, what this app does not draw, and what is written twice: 25 KB of the 256
  // that a bundle may have.
  dropTestTags: true,
  dropUnusedTypes: true,
  shortChildren: true,
  shareStrings: true,
  watch: process.argv.includes('--watch'),
})
if (result.sha256) console.log(`dist/native.js: ${result.bytes} bytes, sha256 ${result.sha256}`)
