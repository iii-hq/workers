// node build.mjs [--watch] → dist/native.js, embedded by src/native_ui.rs
// (build.rs runs this when the sources are newer than the bundle).
import { buildNativeUi } from '@iii-dev/native-ui/build'

const result = await buildNativeUi({
  entry: 'src/app.tsx',
  outfile: 'dist/native.js',
  ns: 'iii-cloud',
  // 512 KiB: every project, its deploys, its logs and the inside of each environment are one app, twice the usual
  // limit. The iii app takes 1 MiB; at 303 KiB a new version compiles once and then evaluates in 3 to 4 ms.
  failBytes: 524_288,
  watch: process.argv.includes('--watch'),
})
if (result.sha256) console.log(`dist/native.js: ${result.bytes} bytes, sha256 ${result.sha256}`)
