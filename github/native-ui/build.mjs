// node build.mjs [--watch] → dist/native.js, embedded by src/native_ui.rs
// (build.rs runs this when the sources are newer than the bundle).
import { buildNativeUi } from '@iii-dev/native-ui/build'
import own from './package.json' with { type: 'json' }

const result = await buildNativeUi({
  entry: 'src/app.tsx',
  outfile: 'dist/native.js',
  ns: 'github',
  // The older pages of what waits took it past the usual 256 KiB; the iii app takes 1 MiB. What JSX hands a component
  // is written short: that took 28 KiB off it.
  ...own.nativeUi,
  watch: process.argv.includes('--watch'),
})
if (result.sha256) console.log(`dist/native.js: ${result.bytes} bytes, sha256 ${result.sha256}`)
