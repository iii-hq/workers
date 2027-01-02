// node build.mjs [--watch] → dist/native.js, embedded by src/native_ui.rs
// (build.rs runs this when the sources are newer than the bundle).
import { buildNativeUi } from '@iii-dev/native-ui/build'
import own from './package.json' with { type: 'json' }

const result = await buildNativeUi({
  entry: 'src/app.tsx',
  outfile: 'dist/native.js',
  ns: 'chat-client',
  // Questions, cards, voice and agents took it over the usual 256 KiB. The field for messages is there twice, as an older
  // app has to draw it and as a newer one does: it has 320 of its own.
  failBytes: own.nativeUi.failBytes,
  // What only the build and the tests read, what this app does not draw, and what is written twice: 25 KB more.
  dropTestTags: true,
  dropUnusedTypes: true,
  shortChildren: true,
  shareStrings: true,
  watch: process.argv.includes('--watch'),
})
if (result.sha256) console.log(`dist/native.js: ${result.bytes} bytes, sha256 ${result.sha256}`)
