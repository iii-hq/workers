// node build.mjs [--watch] → dist/native.js, embedded by src/native_ui.rs
// (build.rs runs this when the sources are newer than the bundle).
import { buildNativeUi } from '@iii-dev/native-ui/build'
import own from './package.json' with { type: 'json' }

// `nativeUi.failBytes`: eight pages and four widgets, with little in them that is there twice. With the panel that can be
// put away they passed the usual 256 KiB by a few hundred bytes, so they have 264 of their own; the app takes up to 1 MiB.
// `dropUnusedTypes`: without the tables of the SDK's components that aren't in it, 6 KiB, it is 258.
const result = await buildNativeUi({
  entry: 'src/app.tsx',
  outfile: 'dist/native.js',
  ns: 'canvas',
  ...own.nativeUi,
  watch: process.argv.includes('--watch'),
})
if (result.sha256) console.log(`dist/native.js: ${result.bytes} bytes, sha256 ${result.sha256}`)
